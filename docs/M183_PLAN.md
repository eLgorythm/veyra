# M183 Plan — encode_fragment keep-set fix (M174 A1 / T-04)

Picked by El 2026-12-10 09:24 WIB. `encode_fragment` in
`crates/veyra-core/src/url.rs` (~:363) over-encodes: `#` →
`%23` and friends; unit test (~:659) pins the wrong behavior.
WHATWG URL fragment percent-encode set: C0 controls, space,
`"`, `<`, `>`, `` ` ``. Fix keep-set to spec, fix the unit
test, add spec cases. Gate: twin driver check location.hash
setter round-trip with `#`, spaces, quotes (extend or new small
gate, continue-on-failure); negctl vs M182 binary
`~/workspace/m182-logs-v/veyra-debug-m182`. Testing chat builds
20 tests concurrently — check for running cargo/suites before
each suite, never two at once; T-04 pin flips to spec after
this lands (parent notifies Testing).
