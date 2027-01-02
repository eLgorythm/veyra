pub static HELPER_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Test-only: next alloc returns this index once (overflow-boundary
/// injection; production value -1 = disabled).
#[cfg(test)]
pub(crate) static INJECT_NEXT_INDEX: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);
/// Alloc helper: one object rooted under dst and, when dst2 >= 0,
/// also under dst2 (same identity). Negative dst = no allocation.
pub(crate) extern "C" fn jit_alloc(dst: i64, dst2: i64) -> i64 {
    // Statistics counter only: Relaxed, no SeqCst per alloc.
    HELPER_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    {
        let inj = INJECT_NEXT_INDEX.swap(-1, std::sync::atomic::Ordering::SeqCst);
        if inj >= 0 { return inj; }
    }
    if dst >= 0 {
        // A1: return the unique append index; native code builds the
        // fresh masked payload from it.
        let idx = boa_engine::jit_internals::jit_alloc_empty_object_two(
            dst as usize,
            (dst2 >= 0).then_some(dst2 as usize),
        );
        return if idx == usize::MAX { -1 } else { idx as i64 };
    }
    dst
}
#[cfg(test)]
mod tests {
    #[test]
    fn alloc_two_dst_no_template_no_panic() {
        let before = super::HELPER_CALLS.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(super::jit_alloc(3, 5), -1, "no template sentinel");
        assert_eq!(super::jit_alloc(-1, -1), -1);
        assert!(super::HELPER_CALLS.load(std::sync::atomic::Ordering::SeqCst) >= before + 2);
    }
}

pub static PROPERTY_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// JIT-23 property helper: numeric data-property read by IC name.
/// Returns a plain f64 slot, or the fork deopt sentinel (kind-5 /
/// masked) for getter/proxy/exotic/primitive/non-numeric, which
/// native code turns into a deopt at the instruction pc.
pub(crate) extern "C" fn jit_get_property(receiver_slot: f64, ic_index: i64) -> f64 {
    PROPERTY_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if ic_index < 0 { return boa_engine::jit_internals::PROPERTY_DEOPT; }
    boa_engine::jit_internals::jit_get_property_by_name(receiver_slot, ic_index as usize)
}

pub static SET_PROPERTY_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// JIT-25 set helper tier-1 + JIT-26 tier-2 set-create: own data
/// writable write, or create after a permitting prototype walk, by
/// IC name. Returns 0 = stored/created, 1 = deopt before any write
/// (setter/non-writable proto/frozen/primitive/exotic), which
/// native turns into a deopt at the instruction pc; interpreter
/// re-executes [[Set]] exactly.
pub(crate) extern "C" fn jit_set_property(receiver_slot: f64, value_slot: f64, ic_index: i64) -> i64 {
    SET_PROPERTY_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if ic_index < 0 { return 1; }
    boa_engine::jit_internals::jit_set_property_by_name(receiver_slot, value_slot, ic_index as usize)
}

pub static DEFINE_PROPERTY_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// JIT-26 DefineOwn helper: create/overwrite own data w/e/c by
/// constant name (no prototype walk). Returns 0 = defined,
/// 1 = deopt before any write, which native turns into a deopt at
/// the instruction pc; interpreter re-executes the opcode exactly.
/// Counter is separate from SET so audits can prove literal
/// creates natively without guessing from a combined count.
pub(crate) extern "C" fn jit_define_property(receiver_slot: f64, value_slot: f64, name_index: i64) -> i64 {
    DEFINE_PROPERTY_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if name_index < 0 { return 1; }
    boa_engine::jit_internals::jit_define_own_property_by_name(receiver_slot, value_slot, name_index as usize)
}

pub static LENGTH_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// JIT-27b length helper tier-1: array/string/ordinary numeric
/// `length` read by IC name. Plain f64, or the fork deopt sentinel
/// for accessor/proxy/exotic/non-numeric/missing, which native
/// turns into a deopt at the instruction pc. Counter separate so
/// audits prove native length without guessing from PROPERTY_CALLS.
pub(crate) extern "C" fn jit_get_length(receiver_slot: f64, ic_index: i64) -> f64 {
    LENGTH_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if ic_index < 0 { return boa_engine::jit_internals::PROPERTY_DEOPT; }
    boa_engine::jit_internals::jit_get_length_property(receiver_slot, ic_index as usize)
}

pub static INDEX_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// JIT-27b index helper tier-1: dense-array numeric element read.
/// Plain f64, or the fork deopt sentinel for hole/sparse/oob/
/// non-numeric element, non-array receiver, or a key outside the
/// plain integer index range; native deopts at the instruction pc
/// and the interpreter runs the exact `[[Get]]`.
pub(crate) extern "C" fn jit_get_index(receiver_slot: f64, object_slot: f64, key_slot: f64) -> f64 {
    INDEX_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    boa_engine::jit_internals::jit_get_property_by_value(receiver_slot, object_slot, key_slot)
}

pub static MOD_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// JIT-27b Mod helper: Cranelift 0.139 has no f64 `frem`, and
/// `l - trunc(l/r)*r` is not exact for large operands. Rust `%`
/// is the platform fmod the fork's `rem_fast` uses; `copysign`
/// keeps the dividend sign incl. `-0` results, `x % 0` is NaN.
pub(crate) extern "C" fn jit_mod(lhs: f64, rhs: f64) -> f64 {
    MOD_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    (lhs % rhs).copysign(lhs)
}
