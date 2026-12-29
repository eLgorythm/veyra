use crate::compile::{compile, compile_osr, compile_osr_masked, Compiled};
use crate::guard::guard_check;
use crate::{LAYOUT_EXTRA, MAX_ARGS, MAX_REGISTERS};

pub struct TierUp { compiled: Compiled, register_count: usize }
impl TierUp {
    pub fn compile(cb: &boa_engine::jit_internals::CodeBlock) -> Option<Self> {
        let rc = cb.jit_register_count() as usize;
        let compiled = compile(cb.jit_bytecode(), cb.jit_bytecode_bytes().len(), rc)?;
        Some(Self { compiled, register_count: rc })
    }
    pub fn compile_osr(cb: &boa_engine::jit_internals::CodeBlock, entry_pc: u32) -> Option<Self> {
        let rc = cb.jit_register_count() as usize;
        if rc > 64 { return None; }
        let compiled = compile_osr(cb.jit_bytecode(), cb.jit_bytecode_bytes().len(), rc, Some(entry_pc as usize))?;
        Some(Self { compiled, register_count: rc })
    }
    /// Guarded OSR compile: dataflow may-mask; Bail (None) if a masked
    /// (non-numeric NaN-slot) register/argument may be read.
    pub fn compile_osr_guarded(cb: &boa_engine::jit_internals::CodeBlock, entry_pc: u32, mask_regs: u64, mask_args: u32) -> Option<Self> {
        let rc = cb.jit_register_count() as usize;
        if rc > 64 { return None; }
        if !guard_check(cb, entry_pc, mask_regs, mask_args, rc) { return None; }
        let compiled = compile_osr_masked(cb.jit_bytecode(), cb.jit_bytecode_bytes().len(), rc, Some(entry_pc as usize), mask_regs, mask_args)?;
        Some(Self { compiled, register_count: rc })
    }
    /// Run guarded OSR; writes regs back, returns outcome.
    pub fn run_osr_outcome(&self, regs_in: &mut [f64]) -> boa_engine::jit_internals::TierUpOutcome {
        use boa_engine::jit_internals::TierUpOutcome;
        let mut regs = vec![0.0f64; self.register_count + 100];
        let n = regs_in.len().min(self.register_count + LAYOUT_EXTRA);
        regs[..n].copy_from_slice(&regs_in[..n]);
        let status = unsafe { self.compiled.run(&mut regs) };
        regs_in[..n].copy_from_slice(&regs[..n]);
        if status == 0 { TierUpOutcome::Completed(regs[self.register_count]) }
        else { TierUpOutcome::Deopt(regs[self.register_count + 98] as u32) }
    }
    /// Run OSR over a full rc+98 register file; returns accumulator.
    pub fn run_osr(&self, regs_in: &[f64]) -> Option<f64> {
        let mut regs = vec![0.0f64; self.register_count + 100];
        let n = regs_in.len().min(self.register_count + LAYOUT_EXTRA);
        regs[..n].copy_from_slice(&regs_in[..n]);
        let rc = unsafe { self.compiled.run(&mut regs) };
        if rc == 0 { Some(regs[self.register_count]) } else { None }
    }
    /// Run from entry; returns (status, accumulator).
    pub fn run_entry(&self) -> (i32, f64) {
        let mut regs = vec![0.0f64; self.register_count + 100];
        let rc = unsafe { self.compiled.run(&mut regs) };
        (rc, regs[self.register_count])
    }
}

pub static COMPILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// VM tier-up hook: compile OSR at entry_pc and run; None = interpreter.
pub fn tier_up_hook(cb: &boa_engine::jit_internals::CodeBlock, pc: u32, regs: &mut [f64]) -> boa_engine::jit_internals::TierUpOutcome {
    use boa_engine::jit_internals::TierUpOutcome;
    let rc = cb.jit_register_count() as usize;
    if rc > MAX_REGISTERS || regs.len() < rc + LAYOUT_EXTRA { return TierUpOutcome::Bail; }
    let argc0 = regs.get(rc + 65).copied().unwrap_or(0.0);
    if !(0.0..=(MAX_ARGS as f64)).contains(&argc0) { return TierUpOutcome::Bail; }
    let mut mask_regs = 0u64;
    for i in 0..rc.min(64) { if regs.get(i).is_some_and(|v| v.is_nan()) { mask_regs |= 1 << i; } }
    let mut mask_args = 0u32;
    let argc = regs.get(rc + 65).copied().unwrap_or(0.0) as usize;
    for j in 0..argc.min(32) { if regs.get(rc + 66 + j).is_some_and(|v| v.is_nan()) { mask_args |= 1 << j; } }
    let Some(tier) = TierUp::compile_osr_guarded(cb, pc, mask_regs, mask_args) else {
        return TierUpOutcome::Bail;
    };
    COMPILES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut mask_stack = 0u64;
    for k in 0..64 { if regs.get(rc + 1 + k).is_some_and(|v| v.is_nan()) { mask_stack |= 1 << k; } }
    boa_engine::jit_internals::set_current_root_map(Some(boa_engine::jit_internals::RootMap {
        regs: mask_regs, args: mask_args, stack: mask_stack,
    }));
    let out = tier.run_osr_outcome(regs);
    boa_engine::jit_internals::set_current_root_map(None);
    out
}
pub fn register_hook() {
    boa_engine::jit_internals::register_tier_up_hook(tier_up_hook);
}
