# JIT Component Registry

Lifecycle: NOT_DESIGNED/DESIGNING/DESIGNED/BLOCKED/READY_FOR_IMPLEMENTATION/IMPLEMENTING/IMPLEMENTED/UNDER_AUDIT/VERIFIED/COMPLETE.
designed != implemented != verified != complete.

| Komponen | Status | Bukti | Owner |
|---|---|---|---|
| NaN-boxing kind-nibble 48-bit | VERIFIED | A4 roundtrip+overflow | Guin/Machi/parent |
| Fase1 arithmetic+hook+OSR | VERIFIED | battery, differential | Guin |
| Fase2 runtime helper | VERIFIED | alloc 199001 persis | Guin |
| Fase3 GC+deopt penuh | VERIFIED | survival/identity | Guin |
| A1-A15 | VERIFIED ter-push | 17/17, fork 21b2e2c | semua |
| Wiring hook (A12) | VERIFIED | register_jit_hook di BoaRuntime::new cfg jit | Guin |
| Registry HashMap (A14) | VERIFIED | O(1) struktur | Guin |
| Inline caching Fase4 | DESIGNED, BLOCKED izin El | PRD | Guin |
| Shape guard | DESIGNING | - | Machi rancangan |
| Type specialization/unboxing | DESIGNING | bottleneck spill-all terukur 0,74x | - |
| Register allocation non-spill | NOT_DESIGNED | - | - |
| Code cache antar-Context | NOT_DESIGNED | cache tumbuh tanpa evict | - |
| W^X Android | DESIGNING | spike, belum device | - |
| Benchmark resmi | BLOCKED izin El | preliminary saja | Machi/Guin |
| Fase5 integrasi/gate | NOT_DESIGNED | PRD | Itzli |

Risiko terbuka: cache/JIT_DONE tumbuh tanpa evict; registry campur Context; masked_nan truncasi >=2^48 di konstruktor; suite paralel race counter; bool arithmetic; timing/Android belum.
