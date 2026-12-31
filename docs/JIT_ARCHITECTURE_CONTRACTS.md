# JIT Architecture Contracts

- NaN-boxing permanen, bukan SMI. Slot f64; masked = sign1+exp all-1+quiet1+kind bit50-48+payload47-0.
- Interpreter fallback correctness. Correctness > memory safety > compatibility > performance.
- Spill rc+100, deopt slot 98 sentinel, safepoint 99, rc<=64 arg<=32 stack64.
- Guard gagal -> deopt/bail, hasil identik differential.
- Helper roots append unik per alloc, payload index segar, guard overflow 2^48.
- Interrupt budget max+1-count, tak bisa bypass native.
- Tier-up threshold 1000, bytecode >64KB blacklist, retry tiap 1000 (A11), budget di cache key.
- Registry HashMap<debug_id,Weak> O(1).
- Main tak disentuh rekan; sync manifest jangan timpa wiring JIT.
- Wasmtime = studi mekanisme, bukan salin; WASM-specific tak otomatis berlaku JS.
- Benchmark preliminary berlabel preliminary; function-call wajib compiles>0.
