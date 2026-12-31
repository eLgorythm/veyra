# JIT Impact Analysis

Wajib tiap perubahan, sebelum implementasi:
1. Komponen terdampak langsung + tidak langsung (cek graf).
2. Invariant runtime berisiko. 3. ABI/interface. 4. GC/memory safety.
5. Deopt. 6. Cross-platform. 7. Battery regresi sasaran (bukan modul diubah saja).
8. Update tracker + progress bar Space.

Contoh: ubah NaN-boxing -> guard, helper, deopt, RootMap, GC, inline cache, specialization, codegen.
Ubah register allocation -> stack map, safepoint, deopt, frame, ABI, GC root visibility.
Ubah helper -> roots, alloc identity, interrupt budget, nested save/restore.

Workflow: Machi PoC+rancangan -> Guin implementasi -> Machi audit+battery -> Itzli parent -> El commit. Tak boleh dilompati.
