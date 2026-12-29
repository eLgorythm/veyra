pub static HELPER_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(crate) extern "C" fn jit_alloc(dst: i64) -> i64 {
    HELPER_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if dst >= 0 { boa_engine::jit_internals::jit_alloc_empty_object(dst as usize); }
    dst
}
