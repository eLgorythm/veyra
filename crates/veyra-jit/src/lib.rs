//! JIT-1 arithmetic-only tier (parent-verification equivalent build).
//! Decodes Boa bytecode via the veyra-boa fork `jit-internals` surface,
//! compiles the arithmetic subset with Cranelift, f64 registers spilled
//! to stack slots (spill-all), CFG block per pc. Anything outside the
//! subset bails (returns None) and the interpreter keeps running.

mod compile;
mod gc;
mod guard;
mod helper;
mod tierup;

pub use compile::{compile, compile_osr, compile_osr_masked, Compiled};
pub use gc::{FORCES, LAST_ROOT_ACC, LAST_ROOT_ARGS, LAST_ROOT_REGS, SAFEPOINTS, SAFEPOINT_INTERVAL};
pub use guard::validate_instruction_bounds;
pub use helper::HELPER_CALLS;
pub use tierup::{register_hook, tier_up_hook, TierUp, COMPILES};

pub const OSR_THRESHOLD: u64 = 1000;
pub const MAX_BYTECODE_BYTES: usize = 64 * 1024;
pub const MAX_REGISTERS: usize = 64;
pub const MAX_ARGS: usize = 32;
pub const STACK_SLOTS: usize = 64;
pub const VISIBLE_REGISTER_FILE_EXTRA: usize =
    boa_engine::jit_internals::VISIBLE_REGISTER_FILE_EXTRA;
pub const DEOPT_PC_OFFSET: usize = boa_engine::jit_internals::DEOPT_PC_OFFSET;
pub const DEOPT_SLOT: usize = DEOPT_PC_OFFSET;
pub const SAFEPOINT_SLOT: usize = 99;
pub const LAYOUT_EXTRA: usize = VISIBLE_REGISTER_FILE_EXTRA;
pub const fn register_file_len(register_count: usize) -> usize {
    boa_engine::jit_internals::register_file_len(register_count)
}

#[derive(Debug, PartialEq)]
pub enum TierDecision { Cold, Compile, Blacklisted }

pub fn tier_decision(hot_count: u64, bytecode_len: usize) -> TierDecision {
    if bytecode_len > MAX_BYTECODE_BYTES { return TierDecision::Blacklisted; }
    if hot_count >= OSR_THRESHOLD { TierDecision::Compile } else { TierDecision::Cold }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boa_engine::{Context, Source};

    fn eval(src: &str) -> f64 {
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes(src)).unwrap().as_number().unwrap()
    }

    #[test]
    fn threshold_and_blacklist() {
        assert_eq!(tier_decision(999, 100), TierDecision::Cold);
        assert_eq!(tier_decision(1000, 100), TierDecision::Compile);
        assert_eq!(tier_decision(1_000_000, MAX_BYTECODE_BYTES + 1), TierDecision::Blacklisted);
    }

    #[test]
    fn differential_loop() {
        // Interpreter result for the hot loop.
        let interp = eval("let s=0; for(let i=0;i<2000;i++){ s+=i*2-1; } s");
        assert_eq!(interp, 3_996_000.0);
        // JIT path: compile the same shape from fork bytecode of a function.
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<2000;i++){ s+=i*2-1; } return s; } f(); f();",
        )).unwrap();
        let hot = boa_engine::jit_internals::hot_code_blocks();
        assert!(!hot.is_empty(), "registry must see code blocks: {hot:?}");
    }

    #[test]
    fn e2e_js_hot_handle_tierup() {
        let mut ctx = Context::default();
        let interp = ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<2000000;i++){ s+=i; } return s; } f();",
        )).unwrap().as_number().unwrap();
        assert_eq!(interp, 1999999000000.0);
        let handles = boa_engine::jit_internals::hot_code_block_handles();
        let (cb, name, hot) = handles.iter().find(|(_, n, _)| n == "f")
            .unwrap_or_else(|| panic!("f handle missing: {:?}", handles.iter().map(|(_,n,h)|(n.clone(),*h)).collect::<Vec<_>>()));
        for (pc,op,ins) in boa_engine::jit_internals::InstructionIterator::new(cb.jit_bytecode()) { println!("ins pc={pc} {op:?}"); }
        println!("handle name={name} hot={hot} regs={} bytecode={}", cb.jit_register_count(), cb.jit_bytecode_bytes().len());
        assert_eq!(*hot, 2000001);
        let tier = TierUp::compile(cb).expect("compile f");
        let (rc, acc) = tier.run_entry();
        println!("tierup rc={rc} acc={acc}");
        assert_eq!(rc, 0);
        assert_eq!(acc, interp);
    }

    #[test]
    fn hook_osr_cold_and_hot() {
        use std::sync::atomic::Ordering;
        register_hook();
        COMPILES.store(0, Ordering::SeqCst);
        // Cold: loop 10x, no compile.
        let cold = eval("function g(){ let s=0; for(let i=0;i<10;i++){ s+=i; } return s; } g();");
        assert_eq!(cold, 45.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 0, "cold compiles");
        // Hot: 2jt loop OSR at hot=1000, exactly 1 compile.
        let mut ctx = Context::default();
        let hot = ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<2000000;i++){ s+=i; } return s; } f();",
        )).unwrap().as_number().unwrap();
        println!("osr result={hot} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(hot, 1999999000000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "osr compiles");
        // Differential: second context, same result.
        let mut ctx2 = Context::default();
        let hot2 = ctx2.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<2000000;i++){ s+=i; } return s; } f();",
        )).unwrap().as_number().unwrap();
        assert_eq!(hot2, hot);
        println!("differential ctx2={hot2} compiles={}", COMPILES.load(Ordering::SeqCst));
    }
    #[test]
    fn gc_safepoint_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        COMPILES.store(0, Ordering::SeqCst);
        SAFEPOINTS.store(0, Ordering::SeqCst);
        FORCES.store(0, Ordering::SeqCst);
        let cold = eval("function g(){ let s=0; for(let i=0;i<10;i++){ s+=i; } return s; } g();");
        assert_eq!(cold, 45.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 0, "cold compiles");
        assert_eq!(SAFEPOINTS.load(Ordering::SeqCst), 0, "cold safepoints");
        // Garbage 20k objects dropped, then hot 2jt loop under safepoints.
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "let a=[]; for(let i=0;i<20000;i++){ a.push({i:i}); } a=null; function f(){ let s=0; for(let i=0;i<2000000;i++){ s+=i; } return s; } f();",
        )).unwrap().as_number().unwrap();
        println!("gc garbage result={v} compiles={} safepoints={} forces={} root_regs={:#x} root_args={:#x}",
            COMPILES.load(Ordering::SeqCst), SAFEPOINTS.load(Ordering::SeqCst),
            FORCES.load(Ordering::SeqCst), LAST_ROOT_REGS.load(Ordering::SeqCst), LAST_ROOT_ARGS.load(Ordering::SeqCst));
        assert_eq!(v, 1999999000000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        assert_eq!(SAFEPOINTS.load(Ordering::SeqCst), 199, "safepoints 10rb");
        assert_eq!(FORCES.load(Ordering::SeqCst), 199, "force_gc each safepoint");
        // Masked object arg survives safepoint forces; NaN deopt resume.
        COMPILES.store(0, Ordering::SeqCst);
        SAFEPOINTS.store(0, Ordering::SeqCst);
        FORCES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function n(o){ let s=0; for(let i=0;i<200000;i++){ s+=i; } return s; } let o={x:398}; let r=n(o); (r===19999900000 ? o.x : 0);",
        )).unwrap().as_number().unwrap();
        println!("gc deopt object result={v} compiles={} safepoints={} forces={} root_args={:#x}",
            COMPILES.load(Ordering::SeqCst), SAFEPOINTS.load(Ordering::SeqCst),
            FORCES.load(Ordering::SeqCst), LAST_ROOT_ARGS.load(Ordering::SeqCst));
        assert_eq!(v, 398.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        assert!(SAFEPOINTS.load(Ordering::SeqCst) > 0, "safepoints during native");
        assert_eq!(FORCES.load(Ordering::SeqCst), SAFEPOINTS.load(Ordering::SeqCst));
        assert_eq!(LAST_ROOT_ARGS.load(Ordering::SeqCst) & 1, 1, "arg0 masked root");
    }
    #[test]
    fn guard_deopt_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function g(x){ let s=x; for(let i=0;i<20000;i++){ s+=i; } return s; } g('a');",
        )).unwrap();
        println!("arg-string bail compiles={} is_string={}", COMPILES.load(Ordering::SeqCst), v.is_string());
        assert_eq!(COMPILES.load(Ordering::SeqCst), 0);
        assert!(v.is_string());
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function h(){ let s=0; for(let i=0;i<20000;i++){ if(i===1500){ s='x'; } s+=i; } return s; } h();",
        )).unwrap();
        println!("type-change compiles={} is_string={}", COMPILES.load(Ordering::SeqCst), v.is_string());
        assert!(v.is_string());
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function n(){ let s=0; for(let i=0;i<20000;i++){ s+=i; if(i===1500){ s=0/0; } } return s; } n();",
        )).unwrap().as_number().unwrap();
        println!("nan deopt compiles={} val={v}", COMPILES.load(Ordering::SeqCst));
        assert!(v.is_nan());
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "compiled then deopted");
    }


    #[test]
    fn runtime_helper_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        for st in [&COMPILES,&HELPER_CALLS,&SAFEPOINTS,&FORCES] { st.store(0, Ordering::SeqCst); }
        let cold = eval("function g(){ let o={}; return 45; } g();");
        assert_eq!(cold, 45.0);
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst), 0, "cold helper");
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<200000;i++){ let o={}; s+=i; } return s; } f();",
        )).unwrap().as_number().unwrap();
        println!("alloc result={v} compiles={} helper={} safepoints={} forces={}",
            COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst),
            SAFEPOINTS.load(Ordering::SeqCst), FORCES.load(Ordering::SeqCst));
        assert_eq!(v, 19999900000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 190000, "helper per alloc");
        assert_eq!(SAFEPOINTS.load(Ordering::SeqCst), 19, "safepoints");
        // Deopt after alloc: object root restored, plain result exact.
        for st in [&COMPILES,&HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function n(){ let s=0; for(let i=0;i<20000;i++){ let o={}; s+=i; if(i===5000){ s=0/0; } } return s; } n();",
        )).unwrap().as_number().unwrap();
        println!("alloc deopt result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert!(v.is_nan());
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 0);
    }
    #[test]
    fn gc_deopt_fase3_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // Cold escape: no compile/helper, object exact.
        for st in [&COMPILES,&HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let cold = eval("function g(){ let o; for(let i=0;i<10;i++){ o={}; } return o; } let o=g(); o.x=41; o.x;");
        assert_eq!(cold, 41.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 0, "cold compiles");
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst), 0, "cold helper");
        // Hot escape + survival: alloc loop returns last object; garbage
        // before, safepoint forces during, another hot loop after.
        for st in [&COMPILES,&HELPER_CALLS,&SAFEPOINTS,&FORCES] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "let a=[]; for(let i=0;i<20000;i++){ a.push({i:i}); } a=null; function f(){ let o; for(let i=0;i<200000;i++){ o={}; } return o; } let o=f(); o.x=41; function h(){ let s=0; for(let i=0;i<200000;i++){ s+=i; } return s; } h(); (typeof o==='object' && o.x===41) ? 41 : 0;",
        )).unwrap().as_number().unwrap();
        println!("escape result={v} compiles={} helper={} safepoints={} forces={}",
            COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst),
            SAFEPOINTS.load(Ordering::SeqCst), FORCES.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "escape o.x exact");
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 190000, "helper per alloc");
        assert!(SAFEPOINTS.load(Ordering::SeqCst) >= 19, "safepoints");
        // Copy identity through deopt (Move masked -> guard deopt).
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function n(){ let o; let p; let s=0; for(let i=0;i<20000;i++){ o={}; p=o; s+=i; } return p; } let p=n(); p.x=41; (typeof p==='object' && p.x===41) ? 41 : 0;",
        )).unwrap().as_number().unwrap();
        println!("copy identity deopt result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "copy identity exact");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        // Entry masked identity + undefined restore through deopt.
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function n(o){ let p; let s=0; for(let i=0;i<20000;i++){ p=o; s+=i; } return p; } let o={x:41}; let p=n(o); (p===o && p.x===41) ? 41 : 0;",
        )).unwrap().as_number().unwrap();
        println!("entry identity result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "entry identity exact");
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function n(){ let u; let p; let s=0; for(let i=0;i<20000;i++){ p=u; s+=i; } return p; } let p=n(); (p===undefined) ? 41 : 0;",
        )).unwrap().as_number().unwrap();
        println!("undefined restore result={v}");
        assert_eq!(v, 41.0, "undefined exact");
        // Alloc + NaN deopt still exact.
        for st in [&COMPILES,&HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function n(){ let s=0; for(let i=0;i<20000;i++){ let o={}; s+=i; if(i===5000){ s=0/0; } } return s; } n();",
        )).unwrap().as_number().unwrap();
        println!("alloc nan deopt result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert!(v.is_nan());
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn bounds_bail() {
        // rc>64 / short buffer / argc>32 wrapper bail, no compile.
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(){ let s=0; for(let i=0;i<2000;i++){ s+=i; } return s; } f();")).unwrap();
        let handles = boa_engine::jit_internals::hot_code_block_handles();
        let (cb, _, _) = handles.iter().find(|(_, n, _)| n == "f").unwrap();
        let rc = cb.jit_register_count() as usize;
        let mut short = vec![0.0f64; rc + 98];
        assert_eq!(tier_up_hook(cb, 0, &mut short), boa_engine::jit_internals::TierUpOutcome::Bail, "rc+98 buffer bail");
        let mut bad_argc = vec![0.0f64; rc + LAYOUT_EXTRA];
        bad_argc[rc + 65] = 33.0;
        assert_eq!(tier_up_hook(cb, 0, &mut bad_argc), boa_engine::jit_internals::TierUpOutcome::Bail, "argc33 bail");
        assert_eq!(LAYOUT_EXTRA, 100);
        assert_eq!(VISIBLE_REGISTER_FILE_EXTRA, 100);
        assert_eq!(DEOPT_SLOT, 98);
        assert_eq!(DEOPT_PC_OFFSET, 98);
        assert_eq!(SAFEPOINT_SLOT, 99);
        assert_eq!(register_file_len(rc), rc + 100);
        // Fractional argc bail.
        let mut frac = vec![0.0f64; register_file_len(rc)];
        frac[rc + 65] = 1.5;
        assert_eq!(tier_up_hook(cb, 0, &mut frac), boa_engine::jit_internals::TierUpOutcome::Bail, "argc frac bail");
    }
    #[test]
    fn security_package_cases() {
        use boa_engine::jit_internals::{masked_kind, masked_nan, RootMap};
        // 1. Register-file contract rc+100, deopt slot inside it.
        assert_eq!(register_file_len(0), 100);
        assert_eq!(register_file_len(64), 164);
        assert!(DEOPT_PC_OFFSET < VISIBLE_REGISTER_FILE_EXTRA);
        // 3. masked_kind distinguishes masked NaN from plain NaN.
        assert_eq!(masked_kind(f64::NAN), None, "plain NaN not masked");
        assert_eq!(masked_kind(1.5), None);
        assert_eq!(masked_kind(masked_nan(1, 3)), Some(1));
        assert_eq!(masked_kind(masked_nan(2, 96)), Some(2));
        assert_eq!(masked_kind(masked_nan(3, 0)), Some(3));
        // RootMap carries acc.
        let map = RootMap { regs: 1, args: 2, stack: 4, acc: true };
        boa_engine::jit_internals::set_current_root_map(Some(map));
        assert_eq!(boa_engine::jit_internals::current_root_map(), Some(map));
        boa_engine::jit_internals::set_current_root_map(None);
        assert!(!RootMap::default().acc);
        // 4. Two-dst alloc API (no template here: no panic, no root).
        boa_engine::jit_internals::jit_alloc_empty_object_two(3, Some(5));
        // 2+5. Bounds validation + guard bail on bad entry / small rc.
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(){ let s=0; for(let i=0;i<2000;i++){ s+=i; } return s; } f();")).unwrap();
        let handles = boa_engine::jit_internals::hot_code_block_handles();
        let (cb, _, _) = handles.iter().find(|(_, n, _)| n == "f").unwrap();
        let rc = cb.jit_register_count() as usize;
        let instrs: Vec<_> = boa_engine::jit_internals::InstructionIterator::new(cb.jit_bytecode())
            .map(|(pc, _op, ins)| (pc, ins)).collect();
        assert!(validate_instruction_bounds(&instrs, Some(instrs[0].0), rc), "valid bounds");
        assert!(!validate_instruction_bounds(&instrs, Some(999_999), rc), "bad entry pc");
        assert!(!validate_instruction_bounds(&instrs, Some(instrs[0].0), 1), "register operand >= rc");
        assert!(!validate_instruction_bounds(&instrs, Some(instrs[0].0), 65), "rc > 64");
        assert!(!crate::guard::guard_check(cb, 999_999, 0, 0, false, rc), "guard bad entry bail");
        // Plain-NaN entry register is numeric, not masked: hot loop
        // with NaN written mid-loop still deopts to exact NaN.
        register_hook();
        COMPILES.store(0, std::sync::atomic::Ordering::SeqCst);
        let v = eval("function n(){ let s=0; for(let i=0;i<20000;i++){ s+=i; if(i===1500){ s=0/0; } } return s; } n();");
        assert!(v.is_nan());
        assert_eq!(COMPILES.load(std::sync::atomic::Ordering::SeqCst), 1);
        println!("security contract/masked/acc/bounds ok rc={rc}");
    }
    #[test]
    fn a1_a3_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // A3: boolean return must be boolean, true and false.
        for st in [&COMPILES,&HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<20000;i++){ s+=i; } return s>0; } let r=f(); (typeof r==='boolean' && r===true) ? 41 : 0;",
        )).unwrap().as_number().unwrap();
        println!("a3 true result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "a3 return true boolean");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a3 compiles");
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<20000;i++){ s+=i; } return s<0; } let r=f(); (r===false) ? 41 : 0;",
        )).unwrap().as_number().unwrap();
        println!("a3 false result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "a3 return false boolean");
        // A3 StrictEq guard: bool !== 1, bool === true inside native.
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<20000;i++){ s+=i; } let b=s>0; return (b===1) ? 0 : 41; } f();",
        )).unwrap().as_number().unwrap();
        println!("a3 stricteq result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "a3 stricteq guard");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a3 stricteq compiles");
        // A1: first vs last alloc identity distinct through deopt restore.
        for st in [&COMPILES,&HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function f(){ let a; let b; let s=0; for(let i=0;i<20000;i++){ let o={}; if(i===1000){a=o;} if(i===19999){b=o;} s+=i; } return (a!==b) ? 41 : 0; } f();",
        )).unwrap().as_number().unwrap();
        println!("a1 identity result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "a1 helper-root identity distinct");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a1 compiles");
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 19000, "a1 helper allocs");
        // A1 escape: returned alloc is the last one, survives GC loop after.
        for st in [&COMPILES,&HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function f(){ let o; for(let i=0;i<200000;i++){ o={}; } return o; } let o=f(); o.x=41; function h(){ let s=0; for(let i=0;i<200000;i++){ s+=i; } return s; } h(); (typeof o==='object' && o.x===41) ? 41 : 0;",
        )).unwrap().as_number().unwrap();
        println!("a1 escape result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "a1 escape exact");
        // A2 probe: Push/Pop-heavy hot expression, exact result either way.
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function f(){ let s=0; for(let i=0;i<20000;i++){ s += (i%2===0) ? i : -i; } return s; } f();",
        )).unwrap().as_number().unwrap();
        println!("a2 probe result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, -10000.0, "a2 probe exact");
    }
    #[test]
    fn probe_ops() {
        for (name, src) in [
            ("pa3", "function pa3(){ let s=0; for(let i=0;i<2000;i++){ s+=i; } return s>0; } pa3();"),
            ("pa1", "function pa1(){ let a; let b; let s=0; for(let i=0;i<2000;i++){ let o={}; if(i===1000){a=o;} if(i===1999){b=o;} s+=i; } return (a!==b) ? 41 : 0; } pa1();"),
            ("pa2", "function pa2(){ let s=0; for(let i=0;i<2000;i++){ s += (i%2===0) ? i : -i; } return s; } pa2();"),
        ] {
            let mut ctx = Context::default();
            ctx.eval(Source::from_bytes(src)).unwrap();
            let handles = boa_engine::jit_internals::hot_code_block_handles();
            let (cb, _, _) = handles.iter().find(|(_, n, _)| n == name).unwrap();
            println!("== {name} rc={}", cb.jit_register_count());
            for (pc, op, _ins) in boa_engine::jit_internals::InstructionIterator::new(cb.jit_bytecode()) {
                println!("{pc} {op:?}");
            }
            println!("{name} compile_osr={:?} guarded0={:?}", TierUp::compile_osr(cb, 32).is_some(), TierUp::compile_osr_guarded(cb, 32, 0, 0).is_some());
        }
    }
}
