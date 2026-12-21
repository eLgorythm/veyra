# M91 Plan — `TCP_NODELAY` on both automation servers (Nagle fix)

## §0 — Scope: two one-line changes, nothing else

M90 proved the ~40 ms tight-loop goto is Nagle/delayed-ACK on the CDP
WebSocket (server produces the response at ~5 ms, the client receives
it at ~45 ms) and verified the fix on CDP only: one line,
`set_nodelay(true)`, tight heavy-sub 46.42 → 9.06 ms (−80%), tight bare
43.42 → 4.89 ms (−89%), idle unchanged. The parent then found BiDi has
the same gap. This milestone ships that fix on **both** servers and
re-gates **both** drivers.

**This is M91.** The fill redesign (b)/(c) shifts to M92, the harness
to M93, the small-fixes bundle to M94. The ROADMAP/GOAL.md "Next: M91
fill redesign" lines are updated in this milestone's wrap-up.

### §0.1 — The two sites (audited by the parent)

Both servers use `tokio::net::TcpStream`. The call is
`let _ = stream.set_nodelay(true);` — Result ignored, matching the M90
experiment and the existing convention (bench servers ×4,
`veyra-net/src/client.rs:1393, 1503`). A whole-tree grep confirms these
are the only two automation-server sockets without it.

1. **CDP** — `crates/veyra-devtools/src/server.rs:340`, top of
   `handle_stream(stream: TcpStream, state: Arc<ServerState>)`. This
   is the exact placement the M90 experiment verified.
2. **BiDi** — `crates/veyra-bidi/src/server.rs:303`, top of
   `run_connection(stream: TcpStream, state: Arc<ServerState>)`,
   BEFORE `tokio_tungstenite::accept_async(stream)`. `run_connection`
   is the single entry point for every accepted BiDi stream (the
   accept arm at :278 hands the raw stream straight to it), so the
   top of `run_connection` — not the accept arm — is the placement,
   mirroring CDP's `handle_stream`.

No other code changes. No new crates, no protocol change, no JS/DOM/
engine change, no behaviour change beyond the socket option. If either
placement does not compile or does not take effect, stop and report —
do not rework the surrounding code to make it fit.

### §0.2 — What is NOT in scope

- The M90 teardown deferral stays reverted (nothing to do with it).
- No change to the bench servers or the HyperClient (they already set
  it). No change to any other socket. No `TCP_NODELAY` on the fixture
  HTTP server or the driver side.
- The `diag-warm-goto.mjs` CDP script is reused as-is. One NEW script
  is added (see §1.2); no other new files except the eval doc.

## §1 — Method: baseline first, then fix, then re-measure

Order matters — the BiDi baseline (Nagle-on) has never been measured.

### §1.1 — Baselines (current tree, BEFORE the fix)

- **CDP:** run the existing `crates/veyra-devtools/tests/client/
  diag-warm-goto.mjs` (release binary). Expect the M90 numbers to
  reproduce: tight heavy-sub mean ~46 ms, tight bare ~43 ms, idle
  ~5.5 ms, wiki tight dclMean ~44.56 ms. If tight heavy-sub comes
  back ~9 ms instead, the tree already has the fix somewhere — stop
  and report (do not proceed on a false baseline).
- **BiDi:** FIRST build the new diag script (§1.2), then run it on
  the current tree. Expect a tight heavy-sub mean in the same ~40–47
  ms band as CDP. This is the number the fix must move.

### §1.2 — New script: `diag-warm-goto-bidi.mjs`

New file `crates/veyra-bidi/tests/client/diag-warm-goto-bidi.mjs`,
`diag-*` prefix (stays OUT of the regression glob, like the CDP one).
Mirror the CDP script's three phases on the same fixtures:

- Phase T (tight): same page, 10 rapid re-gotos of `/heavy-sub.html`
  (heavy-sub fixture: 1 external sheet + 1 external script + 20
  `<img>`), per-goto DCL ms + mean/median. Also a tight bare page.
- Phase I (idle gaps): same, 50 ms sleep between gotos.
- Phase W (wiki peak): 6 rapid re-gotos of `/wiki.html`, server
  VmRSS sampled after each goto + after 500 ms settle.

Differences from the CDP script: drive with Puppeteer over BiDi
(`puppeteer-core`, `puppeteer.connect({ browserWSEndpoint })` against
a spawned release `veyra bidi --port 0`, port parsed from stdout —
the pattern in `puppeteer-scroll-bidi.mjs`, except RELEASE binary,
not debug). Same JSON-line output shape as the CDP script so the two
can be compared directly. Fixture server: copy the CDP script's
fixture server (127.0.0.1, no live sites). Kill the server on exit.

### §1.3 — Apply the fix, rebuild, re-measure

Apply the two lines (§0.1), `cargo build --offline` debug + release
(the binary, not just the libraries — gate scripts run the binary),
then re-run BOTH diag scripts on the release binary.

## §2 — Gate 1: timing (diag scripts, release, 10 samples each)

| metric | threshold (BOTH drivers) | CDP measured (M90) |
|---|---|---|
| tight heavy-sub mean | ≤ 15 ms | 9.06 ms |
| tight heavy-sub median | ≤ 15 ms | 9.34 ms |
| tight bare mean | ≤ 8 ms | 4.89 ms |
| idle heavy-sub mean | ≤ 8 ms (unchanged) | 5.83 ms |
| wiki tight dclMean | ≤ 44.56 ms (no regression vs Nagle-on baseline) | 37.87 ms |

The gate is the tight-loop win on BOTH drivers plus no regression
anywhere else. Wiki is parse/style-dominated, so it only has to not
get worse. If BiDi's tight mean does not drop into the same band as
CDP's, the fix did not take effect on that path — investigate, do not
lower the threshold.

## §3 — Gate 2: memory (live Wikipedia audit)

`audit-rss-server.mjs` (copied from M74, unmodified): load live
Wikipedia twice with 5 s idle sleeps, log VmRSS/VmHWM, verdict
AUDIT-OK. Anchors (M90 reverted tree / M74): blank ~18,836 KiB,
wiki-1 after-load ~80,868 KiB, **second-load retention ≤ +18 MiB**
(M74 anchor +16.9–17.1 MiB; the M90 N=2 build's +25.2 MiB was the
deferral mechanism holding an extra dead tree — that mechanism is
gone, so the anchor stands). A socket option cannot move RSS; this
gate exists to prove it didn't.

## §4 — Gate 3: full suite on the final tree

Battery + regressions + raw + Gate 3 + probes, release binary, idle
VM. Expected numbers = the M90 parent baselines EXACTLY (a two-line
transport change must move nothing else):

- Battery: default **1394/0**, real-text **1414/0**, no-default
  **1394/0**, stub **52/0**, true-no-default **71/47** (exit 101,
  expected; failure set byte-identical to M89/M90), fuzz **2000/2000**,
  M11 **✓✓**, cross-check **4325/47**.
- Regressions **91/91**, raw **9/9**, Gate 3 **23/23**, probes **11/11**
  CDP + **11/11** BiDi (all `firstFailure: null`).

## §5 — Eval doc

`docs/NAGLE_NODELAY_EVALUATION.md`, §§1–6 by the builder, §7 left as
"## §7 — [Parent fills in.]". Contents: §1 method (baseline-first
order), §2 the two sites + why `run_connection` top (not the accept
arm), §3 Gate 1 numbers (baseline vs fixed, both drivers, with the
BiDi baseline that never existed before), §4 Gate 2 audit, §5 Gate 3
numbers, §6 verification on the final tree (grep: exactly two
`set_nodelay` additions in the automation servers; no other diff in
the tree besides the new diag script + this doc).

## §6 — Working rules (standing, from AGENTS.md)

- ONE builder subagent; all long output to log files in
  `~/workspace/m91-logs/`, concise one-line report-back to the parent.
- Copy ALL FOUR suite drivers from `m90-logs-v` (`run-battery.sh`,
  `run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`) and update the
  hardcoded `L=` in EVERY one FIRST, then diff all four against the
  previous milestone's before the first run.
- `cargo build --offline` (debug + release) before gates. Run suites
  SEQUENTIALLY; never start a second full cargo run beside a live one.
  Gate scripts run on an IDLE VM. All workspace runs use
  `--no-fail-fast`. Keep verification logs OUTSIDE /tmp.
- Every `muse.exec` call is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`
  in the SAME command as every cargo invocation.
- Never probe Shopee/Tokopedia/TikTok/banks (not needed here; the
  audit uses live Wikipedia only, as M74/M90 did).
- The builder's report-back must be ONE short message: Gate 1/2/3
  numbers + whether the BiDi baseline reproduced the ~40 ms band +
  the eval doc path. No widget tokens.
