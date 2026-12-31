# Contributing to Veyra

Thank you for your interest in Veyra.

## Licensing of contributions

Veyra is licensed under the GNU Affero General Public License,
version 3 only (AGPL-3.0-only). See [`LICENSE`](LICENSE).

By submitting a contribution (code, documentation, tests, or any other
material) to this project, you agree that:

1. You are the original author of the contribution, or you have the right
   to submit it under these terms.
2. You grant Elfan Dwi Saputra (0xFND Labs) a perpetual, worldwide,
   non-exclusive, royalty-free, irrevocable license to use, reproduce,
   modify, distribute, sublicense, and relicense your contribution as
   part of Veyra, including under license terms other than the
   AGPL-3.0-only.
3. You retain copyright in your contribution; this agreement is a license
   grant, not a copyright assignment.

If you do not agree to these terms, please do not submit contributions.

## Ground rules

- The engine is hand-written Rust. Do not add Chromium, Blink, WebKit,
  Gecko, Servo, CEF, Electron, QtWebEngine, or Android WebView as a
  foundation or dependency.
- Tests must measure real behavior: no mocks, no engine changes made only
  to pass a test.
- Keep changes modular and scoped; explain the mechanism, not just the
  symptom, in commit messages.
