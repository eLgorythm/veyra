# M267 Plan — Checkbox activation events (React toggle-all)

El gassed 2026-12-30 from Benchmark chat. React TodoMVC
.toggle-all click: checked flips, React state never updates,
0/100 completed (sandbox + El Fedora). Repro
tools/benchmark/react-bench.mjs.
Audit first: activation behavior order click/input/change,
bubbling/composed, trusted flags, label activation, checked
IDL vs attribute, React root listener expectations.
Fix class, not fixture. Gate twins incl React-style root
listener fixture + checkbox order; negctl M266 fails.
Full chain. After DONE notify Benchmark chat to rerun.
