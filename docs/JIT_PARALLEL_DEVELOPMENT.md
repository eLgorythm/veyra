# JIT Parallel Development

Track A Correctness/Runtime: audit optimasi Fase1-3 (bottleneck, helper overhead+alloc, root tracking), Context isolation, evict cache.
Track B Native: W^X, executable memory lifecycle, code cache design, Cranelift pipeline, profiling.
Track C Optimization: inline caching (ditahan), shape guard design, specialization design, OSR refinement.

Paralel aman: desain B+C sambil audit A, asal kontrak interface disepakati dulu.
Tidak paralel: dua track menyentuh jit_internals/roots/guard bersamaan; Fase4 implementasi sebelum Gas El; benchmark resmi sebelum izin El.
Integrasi: satu patch per repo, urutan Machi->Guin->Machi->parent->El.
