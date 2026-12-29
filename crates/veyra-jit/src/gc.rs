pub static SAFEPOINTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static FORCES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static LAST_ROOT_REGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static LAST_ROOT_ARGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static LAST_ROOT_ACC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub const SAFEPOINT_INTERVAL: u64 = 10_000;
/// Native safepoint helper: registers already spilled to the register
/// file by generated code; masked slots are not read here (guard-only).
/// Forces GC under the current root map, then native reloads slots.
pub(crate) extern "C" fn jit_safepoint(mask_regs: i64, mask_args: i64) -> i64 {
    use std::sync::atomic::Ordering;
    SAFEPOINTS.fetch_add(1, Ordering::SeqCst);
    if let Some(map) = boa_engine::jit_internals::current_root_map() {
        LAST_ROOT_REGS.store(map.regs, Ordering::SeqCst);
        LAST_ROOT_ARGS.store(u64::from(map.args), Ordering::SeqCst);
        LAST_ROOT_ACC.store(map.acc, Ordering::SeqCst);
        debug_assert_eq!(map.regs, mask_regs as u64);
        debug_assert_eq!(u64::from(map.args), mask_args as u64);
    }
    boa_engine::jit_internals::jit_force_gc();
    FORCES.fetch_add(1, Ordering::SeqCst);
    mask_regs
}
