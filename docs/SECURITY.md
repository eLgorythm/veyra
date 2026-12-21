# Veyra Security

**Browser:** Veyra · **Engine:** Veyra Core · **Automation:** Veyra DevTools

## 1. Threat model

Websites are **untrusted content**. The engine must survive malicious HTML,
CSS, JavaScript, images, and network responses without memory unsafety,
without leaking data across origins, and without letting a page touch the
local filesystem or other tabs' data.

## 2. Defaults (binding)

- **TLS verification is never disabled.** Future networking uses `rustls`
  with the platform trust store; there is no insecure-mode flag, no
  `danger_accept_invalid_certs`, and no way for a page to request weaker
  validation. A certificate error is a hard failure, not a click-through
  in early phases.
- **Mixed content is blocked** (active content always; passive content
  policy decided in Phase 3, default deny).
- **No arbitrary native code execution** from web content. JS runs only
  inside the chosen JS runtime (Boa/QuickJS), never as host code.
- **No local file access** from pages. `file:` URLs, if ever supported,
  are read-only and origin-isolated; directory listing is not a feature.
- **DevTools (Veyra DevTools) is opt-in and loopback-only.** Default:
  disabled, nothing listens. When enabled: binds `127.0.0.1:9222` only,
  never `0.0.0.0`, no auth bypass, and enabling it requires explicit user
  action. Remote debugging needs explicit configuration *and*
  authentication — to be designed in Phase 6, not improvised.
- **Passwords and tokens are never stored in plaintext.** Credential
  storage uses the platform keystore (Android Keystore / Linux
  Secret Service) from Phase 3; until then, no password storage exists
  at all.
- **Downloads** are user-confirmed, sandboxed to the downloads directory,
  and never auto-executed.
- **Cookies:** `Secure` + `HttpOnly` respected; third-party cookies
  blocked by default (tracking protection, Phase 3+); `SameSite` enforced
  from the networking phase onward.

## 3. What is NOT yet true (honest status, Milestone 1)

| Claim | Status |
| --- | --- |
| Process isolation / sandboxing | **NOT implemented.** All tabs share one process. Do not claim otherwise. Designed in Phase 7. |
| Site isolation / origin isolation | **NOT implemented.** Architecture only (separate `Document` per tab; no cross-tab DOM access by construction). |
| CSP enforcement | **NOT implemented** (no networking/fetch yet). |
| CORS enforcement | **NOT implemented** (no fetching yet). |
| Permission prompts | **NOT implemented** (no camera/mic/geolocation APIs exist). |
| Private browsing isolation | **NOT implemented** (config flag exists; no separate storage profile yet). |
| Fuzzing | **NOT run yet.** HTML parser is new hand-written code and is the first fuzz target in Phase 7. |

## 4. Memory safety

- Rust, `#![forbid(unsafe_code)]` is the goal for engine crates; any
  future `unsafe` block requires a `// SAFETY:` comment stating the
  invariant and a test. (Milestone 1 crates currently contain no
  `unsafe` at all.)
- The HTML parser never panics on adversarial input: all indexing is
  bounds-checked, recursion in traversal/serialization is depth-limited
  (see `veyra-dom` — deeply nested input is cut off rather than
  stack-overflowing), and diagnostics are collected instead of aborting.
- Dependencies are audited with `cargo audit` before each release;
  `Cargo.lock` is committed for binaries.

## 5. Supply chain

- Dependencies are pinned by `Cargo.lock`; new dependencies need a
  decision entry in `ENGINE_DECISIONS.md` (license, role, why not an
  engine piece).
- No dependency is fetched from a git URL at build time without review;
  crates.io only, with vendoring considered for releases.
- Build scripts (`build.rs`) are avoided unless a dependency requires
  one; none exist in Milestone 1.

## 6. Reporting

Security issues in Veyra Core: report privately to 0xFND Labs (contact
to be published when the repository goes public). Do not file public
issues with exploit details.
