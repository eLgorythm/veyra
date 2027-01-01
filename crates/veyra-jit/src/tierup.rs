use crate::compile::{compile, compile_osr, compile_osr_masked, Compiled};
use crate::guard::guard_check;
use crate::{register_file_len, DEOPT_SLOT, MAX_ARGS, MAX_REGISTERS, SAFEPOINT_SLOT};

/// JIT27b: name tables built once at compile and shared by
/// `Rc`; re-entry swaps the `Rc` into the fork helper tables
/// (O(1)) instead of cloning `Vec<JsString>` per native run.
pub struct TierUp {
    compiled: Compiled,
    register_count: usize,
    names: std::rc::Rc<Vec<boa_engine::JsString>>,
    const_names: std::rc::Rc<Vec<Option<boa_engine::JsString>>>,
}
/// Build the IC/constant name tables for a code block, each
/// only when the (cached, JIT27a) scan flags say the bytecode
/// uses it; empty tables otherwise.
fn name_tables(cb: &boa_engine::jit_internals::CodeBlock)
    -> (std::rc::Rc<Vec<boa_engine::JsString>>, std::rc::Rc<Vec<Option<boa_engine::JsString>>>)
{
    let (has_ic, has_define) = cb.jit_property_scan_flags();
    NAME_TABLE_BUILDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let names = if has_ic {
        cb.jit_inline_caches().iter().map(|ic| ic.jit_name()).collect()
    } else { Vec::new() };
    let const_names = if has_define {
        (0..cb.jit_constant_count()).map(|i| cb.jit_constant_string(i)).collect()
    } else { Vec::new() };
    (std::rc::Rc::new(names), std::rc::Rc::new(const_names))
}
/// JIT27b proof surface: name tables built (compile time only;
/// re-entry runs must not move this).
pub static NAME_TABLE_BUILDS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
/// Encode a fork budget into the runtime slot (JIT27b):
/// +inf = uncounted (incl. > 2^53, where f64 stops being exact
/// and the fork already treats the writeback as uncounted).
fn budget_slot(budget: u64) -> f64 {
    if budget <= (1u64 << 53) { budget as f64 } else { f64::INFINITY }
}
impl TierUp {
    pub fn compile(cb: &boa_engine::jit_internals::CodeBlock) -> Option<Self> {
        let rc = cb.jit_register_count() as usize;
        if rc > MAX_REGISTERS { return None; }
        let compiled = compile(cb.jit_bytecode(), cb.jit_bytecode_bytes().len(), rc)?;
        let (names, const_names) = name_tables(cb);
        Some(Self { compiled, register_count: rc, names, const_names })
    }
    pub fn compile_osr(cb: &boa_engine::jit_internals::CodeBlock, entry_pc: u32) -> Option<Self> {
        let rc = cb.jit_register_count() as usize;
        if rc > MAX_REGISTERS { return None; }
        let compiled = compile_osr(cb.jit_bytecode(), cb.jit_bytecode_bytes().len(), rc, Some(entry_pc as usize))?;
        let (names, const_names) = name_tables(cb);
        Some(Self { compiled, register_count: rc, names, const_names })
    }
    /// Guarded OSR compile: dataflow may-mask; Bail (None) if a masked
    /// (non-numeric NaN-slot) register/argument may be read.
    pub fn compile_osr_guarded(cb: &boa_engine::jit_internals::CodeBlock, entry_pc: u32, mask_regs: u64, mask_args: u32) -> Option<Self> {
        // Conservative: accumulator assumed masked.
        Self::compile_osr_guarded_acc(cb, entry_pc, mask_regs, mask_args, true)
    }
    pub(crate) fn compile_osr_guarded_acc(cb: &boa_engine::jit_internals::CodeBlock, entry_pc: u32, mask_regs: u64, mask_args: u32, acc_masked: bool) -> Option<Self> {
        let rc = cb.jit_register_count() as usize;
        if rc > MAX_REGISTERS { return None; }
        if !guard_check(cb, entry_pc, mask_regs, mask_args, acc_masked, rc) { return None; }
        // JIT27b: no budget parameter — budget is a runtime slot,
        // so this tier serves every RuntimeLimit (cache key has
        // no budget either).
        let compiled = compile_osr_masked(cb.jit_bytecode(), cb.jit_bytecode_bytes().len(), rc, Some(entry_pc as usize), mask_regs, mask_args)?;
        let (names, const_names) = name_tables(cb);
        Some(Self { compiled, register_count: rc, names, const_names })
    }
    /// Run guarded OSR; writes regs back, returns outcome.
    pub fn run_osr_outcome(&self, regs_in: &mut [f64]) -> boa_engine::jit_internals::TierUpOutcome {
        self.run_osr_outcome_budget(regs_in, u64::MAX)
    }
    /// Run with an explicit A5 budget in the runtime slot;
    /// remaining budget is written back to the same slot.
    pub fn run_osr_outcome_budget(&self, regs_in: &mut [f64], budget: u64) -> boa_engine::jit_internals::TierUpOutcome {
        use boa_engine::jit_internals::TierUpOutcome;
        if let Some(slot) = regs_in.get_mut(self.register_count + SAFEPOINT_SLOT) {
            *slot = budget_slot(budget);
        }
        // JIT22: run in place when the caller already gave a full
        // register file (the VM hook always does); the vec copy
        // pair was per-run overhead on every tier-up.
        if regs_in.len() >= register_file_len(self.register_count) {
            let status = unsafe { self.compiled.run(regs_in) };
            return if status == 0 { TierUpOutcome::Completed(regs_in[self.register_count]) }
            else { TierUpOutcome::Deopt(regs_in[self.register_count + DEOPT_SLOT] as u32) };
        }
        let mut regs = vec![0.0f64; register_file_len(self.register_count)];
        let n = regs_in.len().min(register_file_len(self.register_count));
        regs[..n].copy_from_slice(&regs_in[..n]);
        regs[self.register_count + SAFEPOINT_SLOT] = budget_slot(budget);
        let status = unsafe { self.compiled.run(&mut regs) };
        regs_in[..n].copy_from_slice(&regs[..n]);
        if status == 0 { TierUpOutcome::Completed(regs[self.register_count]) }
        else { TierUpOutcome::Deopt(regs[self.register_count + DEOPT_SLOT] as u32) }
    }
    /// Run OSR over a full register_file_len(rc) register file.
    pub fn run_osr(&self, regs_in: &[f64]) -> Option<f64> {
        let mut regs = vec![0.0f64; register_file_len(self.register_count)];
        let n = regs_in.len().min(register_file_len(self.register_count));
        regs[..n].copy_from_slice(&regs_in[..n]);
        regs[self.register_count + SAFEPOINT_SLOT] = f64::INFINITY;
        let rc = unsafe { self.compiled.run(&mut regs) };
        if rc == 0 { Some(regs[self.register_count]) } else { None }
    }
    /// Run from entry; returns (status, accumulator).
    pub fn run_entry(&self) -> (i32, f64) {
        let mut regs = vec![0.0f64; register_file_len(self.register_count)];
        regs[self.register_count + SAFEPOINT_SLOT] = f64::INFINITY;
        let rc = unsafe { self.compiled.run(&mut regs) };
        (rc, regs[self.register_count])
    }
}

pub static COMPILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// JIT24: native runs actually entered (cache hits included);
/// re-entry proof is RUNS rising per call while COMPILES stays 1.
pub static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// VM tier-up hook: compile OSR at entry_pc and run; None = interpreter.
pub fn tier_up_hook(cb: &boa_engine::jit_internals::CodeBlock, pc: u32, regs: &mut [f64], budget: u64) -> boa_engine::jit_internals::TierUpOutcome {
    use boa_engine::jit_internals::TierUpOutcome;
    let rc = cb.jit_register_count() as usize;
    if rc > MAX_REGISTERS || regs.len() < register_file_len(rc) { return TierUpOutcome::Bail; }
    let argc0 = regs.get(rc + 65).copied().unwrap_or(0.0);
    if !(0.0..=(MAX_ARGS as f64)).contains(&argc0) || argc0.fract() != 0.0 { return TierUpOutcome::Bail; }
    let mut mask_regs = 0u64;
    for i in 0..rc.min(MAX_REGISTERS) { if regs.get(i).is_some_and(|v| boa_engine::jit_internals::masked_kind(*v).is_some()) { mask_regs |= 1 << i; } }
    let mut mask_args = 0u32;
    let argc = regs.get(rc + 65).copied().unwrap_or(0.0) as usize;
    for j in 0..argc.min(MAX_ARGS) { if regs.get(rc + 66 + j).is_some_and(|v| boa_engine::jit_internals::masked_kind(*v).is_some()) { mask_args |= 1 << j; } }
    // A15: missing arguments are undefined, not the stale/zero slot
    // past argc. Fill masked-undefined and mark masked for guard.
    for j in argc.min(MAX_ARGS)..MAX_ARGS {
        if let Some(slot) = regs.get_mut(rc + 66 + j) { *slot = boa_engine::jit_internals::masked_nan(3, 0); }
        mask_args |= 1 << j;
    }
    let mask_acc = regs.get(rc).is_some_and(|v| boa_engine::jit_internals::masked_kind(*v).is_some());
    // A11 retry cache: repeat hook (e.g. deopt then re-entry) reuses
    // the compiled tier instead of recompiling every time. JIT27b:
    // budget is a runtime slot, not baked, so it is NOT part of
    // the key — one tier serves tight and loose RuntimeLimits,
    // each run deopting exactly at its own budget (A5).
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::HashMap<(u64,u32,u64,u32,bool), std::rc::Rc<TierUp>>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
        // JIT22 negative cache: a bail (subset/guard) is
        // deterministic for (codeblock, pc, masks) and independent
        // of budget, yet the fork retries every 1000 hot and each
        // retry re-scanned guard dataflow over the whole bytecode.
        // Bail-heavy shapes (calls/property) paid that forever.
        // Different masks still retry (A11 masked-arg recovery).
        static BAILS: std::cell::RefCell<std::collections::HashSet<(u64,u32,u64,u32,bool)>> =
            std::cell::RefCell::new(std::collections::HashSet::new());
    }
    let bail_key = (cb.jit_debug_id(), pc, mask_regs, mask_args, mask_acc);
    if BAILS.with(|b| b.borrow().contains(&bail_key)) { return TierUpOutcome::Bail; }
    let key = bail_key;
    let tier = CACHE.with(|c| c.borrow().get(&key).cloned());
    let tier = match tier {
        Some(t) => t,
        None => {
            let Some(t) = TierUp::compile_osr_guarded_acc(cb, pc, mask_regs, mask_args, mask_acc) else {
                BAILS.with(|b| { b.borrow_mut().insert(bail_key); });
                return TierUpOutcome::Bail;
            };
            COMPILES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let t = std::rc::Rc::new(t);
            CACHE.with(|c| { c.borrow_mut().insert(key, t.clone()); });
            t
        }
    };
    // JIT22: operand area only (slots below argc are argument
    // mirrors/stale, never operand roots at the tier-up door).
    let mut mask_stack = 0u64;
    for k in argc.min(64)..64 { if regs.get(rc + 1 + k).is_some_and(|v| boa_engine::jit_internals::masked_kind(*v).is_some()) { mask_stack |= 1 << k; } }
    // A8: preserve any outer run's root map; nested tier-up must not
    // clobber it to None on exit.
    let prev_root_map = boa_engine::jit_internals::current_root_map();
    boa_engine::jit_internals::set_current_root_map(Some(boa_engine::jit_internals::RootMap {
        regs: mask_regs, args: mask_args, stack: mask_stack, acc: mask_acc,
    }));
    // JIT-23: IC name table for the property helper, restored after
    // (nested runs swap their own table in/out). JIT27b: tables
    // live in the compiled TierUp as Rc (built once at compile,
    // scan flags cached JIT27a); re-entry swaps Rc pointers O(1)
    // instead of cloning Vec<JsString> per run.
    let prev_names = boa_engine::jit_internals::set_property_names(tier.names.clone());
    let prev_const_names = boa_engine::jit_internals::set_constant_names(tier.const_names.clone());
    RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out = tier.run_osr_outcome_budget(regs, budget);
    boa_engine::jit_internals::set_constant_names(prev_const_names);
    boa_engine::jit_internals::set_property_names(prev_names);
    boa_engine::jit_internals::set_current_root_map(prev_root_map);
    out
}
pub fn register_hook() {
    boa_engine::jit_internals::register_tier_up_hook(tier_up_hook);
}
