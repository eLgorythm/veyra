pub static SAFEPOINTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static FORCES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static LAST_ROOT_REGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static LAST_ROOT_ARGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static LAST_ROOT_ACC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub const SAFEPOINT_INTERVAL: u64 = 10_000;
/// Native safepoint helper. Generated code spilled regs+acc+sp to
/// `regs` (operand stack already lives in regs memory); argument
/// slots cannot hold helper payloads (entry-written only), so live
/// kind-1 payloads are exactly in regs[0..=rc] plus the operand
/// stack regs[rc+1..rc+1+sp]. Prune dead helper roots first
/// (without prune every force marks all objects allocated so far
/// in the run; JIT-21: alloc 1m was ~11x interpreter), then
/// JIT24 conditional force: only when native allocs since the
/// last force / live-root pressure / 100-safepoint backstop say
/// so. FORCES counts real forces only.
/// Counters are statistics only: Relaxed, no SeqCst per safepoint.
///
/// # Safety
/// `regs` must point to a register file of at least rc+66 slots.
pub(crate) extern "C" fn jit_safepoint(mask_regs: i64, mask_args: i64, regs: *const f64, rc: i64) -> i64 {
    use std::sync::atomic::Ordering;
    SAFEPOINTS.fetch_add(1, Ordering::Relaxed);
    if let Some(map) = boa_engine::jit_internals::current_root_map() {
        LAST_ROOT_REGS.store(map.regs, Ordering::Relaxed);
        LAST_ROOT_ARGS.store(u64::from(map.args), Ordering::Relaxed);
        LAST_ROOT_ACC.store(map.acc, Ordering::Relaxed);
        debug_assert_eq!(map.regs, mask_regs as u64);
        debug_assert_eq!(u64::from(map.args), mask_args as u64);
    }
    let rc = rc.max(0) as usize;
    // SAFETY: caller contract above; sp slot is regs[rc+65].
    let slots = unsafe { std::slice::from_raw_parts(regs, rc + 66) };
    let sp = slots[rc + 65];
    let sp = if sp.is_finite() && sp > 0.0 { (sp as usize).min(crate::STACK_SLOTS) } else { 0 };
    let mut live: Vec<usize> = Vec::new();
    for &v in slots[..=rc].iter().chain(&slots[rc + 1..rc + 1 + sp]) {
        let bits = v.to_bits();
        if bits & boa_engine::jit_internals::MASKED_NAN_BASE
            == boa_engine::jit_internals::MASKED_NAN_BASE
            && (bits >> 48) & 0x7 == 1
        {
            live.push((bits & boa_engine::jit_internals::MASKED_PAYLOAD_MASK) as usize);
        }
    }
    live.sort_unstable();
    live.dedup();
    boa_engine::jit_internals::prune_helper_roots(&live);
    if boa_engine::jit_internals::jit_maybe_force_gc(live.len()) {
        FORCES.fetch_add(1, Ordering::Relaxed);
    }
    mask_regs
}
