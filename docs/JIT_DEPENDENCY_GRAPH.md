# JIT Dependency Graph

Baseline terverifikasi 31 Des 2026: fork `veyra-boa 21b2e2c`, `veyra-jit f81409b`, main `a4c42db` lokal (pecah runtime.rs). A1–A15 tuntas ter-push. Fase 4 ditahan El. Progress ±45% (100% = semantik benar + stabil + performa terukur > interpreter).

Klasifikasi: HARD (tak bisa jalan tanpa), INTERFACE (kontrak dulu), SOFT, REGRESSION (wajib battery sasaran).

## Graf (sumber -> target : kelas : alasan : validasi)

### Value representation
- NaN-boxing -> semua komponen : HARD : slot f64 satu-satunya representasi : differential test
- Masked kind-nibble (4 bit, 16 kind) -> guard, helper, deopt, RootMap : HARD : decode jenis : roundtrip kind 1-4 payload maks
- Payload identitas 48-bit -> helper roots, StrictEq : HARD : identitas object : alloc >2^20 distinct, guard overflow 2^48
- Bool kind-4 -> StrictEq/JumpIf : REGRESSION : aritmetika bool belum khusus

### Runtime & correctness
- Runtime helper -> alloc, GC roots : HARD : object lahir di native : helper count persis
- Type guard -> deopt : HARD : guard gagal bail : differential
- Deopt (sentinel slot 98) -> frame reconstruction : HARD : resume pc : deopt pc0
- RootMap/safepoint (slot 99) -> GC : HARD : root terlihat GC : force_gc survival
- Interrupt budget -> tier-up : HARD : limit tak bisa bypass (A5)
- Context/realm isolation -> registry : INTERFACE : registry thread_local campur Context = risiko terbuka

### Execution & optimization
- Bytecode -> Cranelift IR -> native : HARD
- Spill rc+100 -> safepoint/deopt/ABI : REGRESSION : layout slot
- Tier-up/OSR (threshold 1000, >64KB blacklist) -> compile : HARD
- Inline caching -> shape guard, property helper, RootMap : HARD (Fase 4, ditahan)
- Shape guard -> deopt : HARD
- Integer/float specialization, loop unboxing -> guard, deopt, spill : INTERFACE (desain boleh, implementasi sesudah Fase 4)
- Register allocation (kini spill-all) -> stack map, safepoint, deopt, ABI, GC root : REGRESSION

### Native code engineering (studi Wasmtime, bukan salin)
- Executable memory/W^X -> code publication : HARD di Android (belum terbukti device)
- Code cache -> invalidation, reclamation : INTERFACE (belum ada antar-Context)
- Compilation pipeline Cranelift 0.139 -> artifact : HARD (ada)
- Profiling/instrumentation -> tier-up : SOFT

### Platform
- Linux x86_64 : VERIFIED sandbox. AArch64/Android : DESIGNING (spike cargo-check). Windows : NOT_DESIGNED.
- ABI/icache sync : HARD per platform.

## Sirkular
1. Guard <-> deopt <-> frame state: dipecah kontrak slot sentinel + pc resume.
2. RootMap <-> helper alloc <-> GC: dipecah kontrak append-unik + snapshot/restore (A8/A9).
3. Inline cache <-> shape <-> deopt: pecah via shape-guard contract sebelum Fase 4.
4. Tier-up <-> compile cache <-> registry: pecah via cache key + budget (A11).
