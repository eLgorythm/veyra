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
