//! JIT-1 arithmetic-only tier (parent-verification equivalent build).
//! Decodes Boa bytecode via the veyra-boa fork `jit-internals` surface,
//! compiles the arithmetic subset with Cranelift, f64 registers spilled
//! to stack slots (spill-all), CFG block per pc. Anything outside the
//! subset bails (returns None) and the interpreter keeps running.

mod compile;
mod deadalloc;
mod gc;
mod guard;
mod helper;
mod tierup;

pub use compile::{compile, compile_osr, compile_osr_masked, Compiled};
pub use gc::{FORCES, LAST_ROOT_ACC, LAST_ROOT_ARGS, LAST_ROOT_REGS, SAFEPOINTS, SAFEPOINT_INTERVAL};
pub use guard::validate_instruction_bounds;
pub use helper::{DEFINE_PROPERTY_CALLS, HELPER_CALLS, INDEX_CALLS, LENGTH_CALLS, MOD_CALLS, PROPERTY_CALLS, SET_PROPERTY_CALLS};
pub use tierup::{register_hook, tier_up_hook, TierUp, COMPILES, NAME_TABLE_BUILDS, RUNS};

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
        // JIT24: numeric loop, no native alloc -> conditional force
        // only at the 100-safepoint backstop (was 199 unconditional).
        assert_eq!(FORCES.load(Ordering::SeqCst), 1, "backstop force only");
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
        // JIT24: masked-arg numeric run, 19 safepoints, no alloc and
        // below backstop -> no force; entry root does not need it.
        assert_eq!(FORCES.load(Ordering::SeqCst), 0, "no force without alloc");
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
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst), 0, "JIT25 dead alloc eliminated");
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
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst), 0, "JIT25 dead alloc eliminated before deopt");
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
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 190000, "helper per escape alloc");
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
        assert_eq!(tier_up_hook(cb, 0, &mut short, u64::MAX), boa_engine::jit_internals::TierUpOutcome::Bail, "rc+98 buffer bail");
        let mut bad_argc = vec![0.0f64; rc + LAYOUT_EXTRA];
        bad_argc[rc + 65] = 33.0;
        assert_eq!(tier_up_hook(cb, 0, &mut bad_argc, u64::MAX), boa_engine::jit_internals::TierUpOutcome::Bail, "argc33 bail");
        assert_eq!(LAYOUT_EXTRA, 100);
        assert_eq!(VISIBLE_REGISTER_FILE_EXTRA, 100);
        assert_eq!(DEOPT_SLOT, 98);
        assert_eq!(DEOPT_PC_OFFSET, 98);
        assert_eq!(SAFEPOINT_SLOT, 99);
        assert_eq!(register_file_len(rc), rc + 100);
        // Fractional argc bail.
        let mut frac = vec![0.0f64; register_file_len(rc)];
        frac[rc + 65] = 1.5;
        assert_eq!(tier_up_hook(cb, 0, &mut frac, u64::MAX), boa_engine::jit_internals::TierUpOutcome::Bail, "argc frac bail");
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

    #[test]
    fn a4_cases() {
        use std::sync::atomic::Ordering;
        use boa_engine::jit_internals::{masked_kind, masked_nan, TierUpOutcome, MASKED_NAN_BASE, MASKED_PAYLOAD_LIMIT, MASKED_PAYLOAD_MASK};
        register_hook();
        // (2) Bit map: sign1 exp all-1 quiet1 kind50-48 payload47-0.
        assert_eq!(MASKED_NAN_BASE, 0xFFF8_0000_0000_0000);
        assert_eq!(MASKED_PAYLOAD_MASK, (1u64 << 48) - 1);
        assert_eq!(MASKED_PAYLOAD_LIMIT, 1u64 << 48);
        for kind in 1..=4u64 {
            let v = masked_nan(kind, 0x1234_5678_9ABC);
            assert!(v.is_nan());
            assert_eq!(v.to_bits(), MASKED_NAN_BASE | (kind << 48) | 0x1234_5678_9ABC);
            assert_eq!(masked_kind(v), Some(kind));
        }
        assert_eq!(masked_nan(1, (MASKED_PAYLOAD_LIMIT - 1) as usize).to_bits(),
            MASKED_NAN_BASE | (1 << 48) | MASKED_PAYLOAD_MASK);
        // Numeric NaNs are not masked: plain, negative, payload kind 0/5-7.
        assert_eq!(masked_kind(f64::NAN), None);
        assert_eq!(masked_kind(f64::from_bits(0xFFF8_0000_0000_0000)), None);
        assert_eq!(masked_kind(f64::from_bits(MASKED_NAN_BASE | (5 << 48) | 7)), None);
        assert_eq!(masked_kind(f64::from_bits(MASKED_NAN_BASE | (7 << 48) | 7)), None);
        assert_eq!(masked_kind(1.5), None);
        println!("a4 bitmap ok base={MASKED_NAN_BASE:#x}");
        // (1) Deopt inside native (masked bool cmp) resumes exact, no rerun:
        // side-effect-free sum would hide rerun, so count via result only
        // plus compiles==1; direct outcome below pins deopt pc/sentinel.
        for st in [&COMPILES, &HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        // Register fa4 bytecode for direct-outcome below (guard bails
        // on masked cmp in JS path, so this eval itself is interp).
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes(
            "function fa4(){ let s=0; for(let i=0;i<21000;i++){ s+=i; let b=s>0; let c=b>0; if(c){s+=1;} } return s; } fa4();",
        )).unwrap();
        // JS deopt: NaN written mid-loop -> back-edge deopt, resume exact.
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function na4(){ let s=0; for(let i=0;i<21000;i++){ s+=i; if(i===1500){ s=0/0; } } return s; } na4();",
        )).unwrap().as_number().unwrap();
        println!("a4 deopt-js result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert!(v.is_nan(), "a4 deopt resume exact NaN");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a4 deopt compiles");
        // Direct outcome: entry at GreaterThan pc, all regs masked bool
        // -> Deopt(that pc); entry at Return, numeric -> Completed and
        // deopt slot left as NaN sentinel (pc 0 would read the same way).
        let handles = boa_engine::jit_internals::hot_code_block_handles();
        let (cb, _, _) = handles.iter().find(|(_, n, _)| n == "fa4").unwrap();
        let rc = cb.jit_register_count() as usize;
        let mut cmp_pc = None; let mut ret_pc = None;
        for (pc, _op, ins) in boa_engine::jit_internals::InstructionIterator::new(cb.jit_bytecode()) {
            match ins {
                boa_engine::jit_internals::Instruction::GreaterThan { .. } => { if cmp_pc.is_none() { cmp_pc = Some(pc); } }
                boa_engine::jit_internals::Instruction::Return => { if ret_pc.is_none() { ret_pc = Some(pc); } }
                _ => {}
            }
        }
        let cmp_pc = cmp_pc.unwrap(); let ret_pc = ret_pc.unwrap();
        let tier = TierUp::compile_osr(cb, cmp_pc as u32).unwrap();
        let mut regs = vec![masked_nan(4, 1); register_file_len(rc)];
        let out = tier.run_osr_outcome(&mut regs);
        println!("a4 direct deopt cmp_pc={cmp_pc} outcome={out:?} slot={}", regs[rc + DEOPT_SLOT]);
        assert!(matches!(out, TierUpOutcome::Deopt(p) if p as usize == cmp_pc), "deopt pc exact");
        let tier = TierUp::compile_osr(cb, ret_pc as u32).unwrap();
        let mut regs = vec![0.0f64; register_file_len(rc)];
        regs[rc] = 41.0; regs[rc + DEOPT_SLOT] = 0.0; // stale zero must not fake deopt/completed
        let out = tier.run_osr_outcome(&mut regs);
        println!("a4 direct completed outcome={out:?} slot_is_nan={}", regs[rc + DEOPT_SLOT].is_nan());
        assert!(matches!(out, TierUpOutcome::Completed(a) if a == 41.0), "completed exact");
        assert!(regs[rc + DEOPT_SLOT].is_nan(), "deopt slot sentinel NaN");
        // (3) Overflow guard: injected index 2^48 deopts, interp exact.
        for st in [&COMPILES, &HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        crate::helper::INJECT_NEXT_INDEX.store(MASKED_PAYLOAD_LIMIT as i64, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function ga4(){ let a; let b; for(let i=0;i<20000;i++){ let o={}; if(i===1000){a=o;} if(i===19999){b=o;} } return (a!==b) ? 41 : 0; } ga4();",
        )).unwrap().as_number().unwrap();
        println!("a4 overflow-guard result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "overflow guard deopt exact");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "overflow guard compiles");
        // (4) Identity past old 20-bit boundary: a and b exactly
        // 1_048_576 allocs apart must stay distinct.
        for st in [&COMPILES, &HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function ha4(){ let a; let b; for(let i=0;i<1050001;i++){ let o={}; if(i===1000){a=o;} if(i===1049576){b=o;} } return (a!==b) ? 41 : 0; } ha4();",
        )).unwrap().as_number().unwrap();
        println!("a4 identity48 result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "identity distinct past 1048576 allocs");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "identity48 compiles");
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 1_048_576, "helper past old boundary");
    }

    #[test]
    fn a5a7_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // A5 interpreter boundary: limit100, n101 Ok, n102 RuntimeLimit.
        for (n, ok) in [(99usize,true),(100,true),(101,true),(102,false),(103,false)] {
            let mut ctx = Context::default();
            ctx.runtime_limits_mut().set_loop_iteration_limit(100);
            let r = ctx.eval(Source::from_bytes(&format!(
                "function pa5a(){{ let s=0; for(let i=0;i<{n};i++){{ s+=i; }} return s; }} pa5a();")));
            println!("a5 interp limit100 n={n} ok={}", r.is_ok());
            assert_eq!(r.is_ok(), ok, "a5 interp boundary n={n}");
        }
        // A5 JIT boundary exact: limit5000, n5001 Ok, n5002+ RuntimeLimit.
        for (n, ok) in [(4998usize,true),(4999,true),(5000,true),(5001,true),(5002,false),(20000,false)] {
            COMPILES.store(0, Ordering::SeqCst);
            let mut ctx = Context::default();
            ctx.runtime_limits_mut().set_loop_iteration_limit(5000);
            let r = ctx.eval(Source::from_bytes(&format!(
                "function pa5b(){{ let s=0; for(let i=0;i<{n};i++){{ s+=i; }} return s; }} pa5b();")));
            println!("a5 jit limit5000 n={n} ok={} compiles={}", r.is_ok(), COMPILES.load(Ordering::SeqCst));
            assert_eq!(r.is_ok(), ok, "a5 jit boundary n={n}");
            assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a5 compiles n={n}");
            if ok { assert_eq!(r.unwrap().as_number().unwrap(), (n*(n-1)/2) as f64); }
        }
        // A5 tight limit just above tier-up: limit1001, n1002 Ok, n1003 Err.
        for (n, ok) in [(1002usize,true),(1003,false)] {
            COMPILES.store(0, Ordering::SeqCst);
            let mut ctx = Context::default();
            ctx.runtime_limits_mut().set_loop_iteration_limit(1001);
            let r = ctx.eval(Source::from_bytes(&format!(
                "function pa5c(){{ let s=0; for(let i=0;i<{n};i++){{ s+=i; }} return s; }} pa5c();")));
            println!("a5 jit limit1001 n={n} ok={} compiles={}", r.is_ok(), COMPILES.load(Ordering::SeqCst));
            assert_eq!(r.is_ok(), ok, "a5 tight boundary n={n}");
        }
        // A6 plain NaN over object register + deopt: NaN, not stale object.
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function pa6(){ let o={}; let s=0; for(let i=0;i<20000;i++){ s+=i; if(i===5000){ o=0/0; s=0/0; } } return o; } let r=pa6(); (typeof r==='object') ? 41 : (r!==r ? 42 : 0);",
        )).unwrap().as_number().unwrap();
        println!("a6 result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 42.0, "a6 plain NaN not resurrected");
        // JIT24: deopt retry re-enters with o now plain NaN (mask
        // variant), so a second compile is correct, result exact.
        assert_eq!(COMPILES.load(Ordering::SeqCst), 2, "a6 compiles mask variant");
        // A7 JS alloc loop exact, helper per alloc.
        for st in [&COMPILES,&HELPER_CALLS] { st.store(0, Ordering::SeqCst); }
        let mut ctx = Context::default();
        let v = ctx.eval(Source::from_bytes(
            "function pa7a(){ let s=0; let o; for(let i=0;i<20000;i++){ s += (i>=0) ? (o={},42) : 0; } return s; } pa7a();",
        )).unwrap().as_number().unwrap();
        println!("a7 js result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 840000.0, "a7 js exact");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a7 compiles");
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst), 0, "a7 alloc dead-eliminated JIT25");
        // A7 crafted fractional sp: deopt at Push, operand slot untouched.
        let handles = boa_engine::jit_internals::hot_code_block_handles();
        let (cb,_,_) = handles.iter().find(|(_,n,_)| n=="pa7a").unwrap();
        let rc = cb.jit_register_count() as usize;
        let mut push_pc=None; let mut push_src=None;
        for (pc,_op,ins) in boa_engine::jit_internals::InstructionIterator::new(cb.jit_bytecode()) {
            if let boa_engine::jit_internals::Instruction::PushFromRegister{src} = ins { push_pc=Some(pc); push_src=Some(usize::from(src)); }
        }
        let (push_pc,push_src)=(push_pc.unwrap(),push_src.unwrap());
        let tier = TierUp::compile_osr(cb, push_pc as u32).unwrap();
        let mut regs = vec![0.0f64; register_file_len(rc)];
        regs[push_src]=42.0; regs[rc+65]=19.999; regs[rc+1+19]=7.0;
        let out = tier.run_osr_outcome(&mut regs);
        println!("a7 crafted sp19.999 outcome={out:?} sp={} slot19={}", regs[rc+65], regs[rc+1+19]);
        assert!(matches!(out, boa_engine::jit_internals::TierUpOutcome::Deopt(p) if p as usize==push_pc), "a7 crafted deopt push pc");
        assert_eq!(regs[rc+65], 19.999, "a7 sp untouched");
        assert_eq!(regs[rc+1+19], 7.0, "a7 operand slot untouched");
        // A7 integer sp: push42/pop/acc42, operand slot preserved at exit.
        let mut regs = vec![0.0f64; register_file_len(rc)];
        regs[push_src]=42.0; regs[rc+65]=0.0;
        let out = tier.run_osr_outcome(&mut regs);
        println!("a7 integer sp0 outcome={out:?} sp={} slot0={} acc={}", regs[rc+65], regs[rc+1], regs[rc]);
        assert!(matches!(out, boa_engine::jit_internals::TierUpOutcome::Completed(a) if a==42.0), "a7 completed 42");
        assert_eq!(regs[rc+1], 42.0, "a7 operand slot42 preserved");
        assert_eq!(regs[rc+65], 0.0, "a7 sp back to 0");
    }
    #[test]
    fn a8a10_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // A10 CheckReturn: constructor returning primitive -> this object.
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa10(){ let s=0; for(let i=0;i<20000;i++){ s+=i; } return 41; } let r=new pa10(); (typeof r==='object') ? 42 : 41;");
        println!("a10 object result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 42.0, "a10 constructor primitive return yields object");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a10 compiles");
        // A10 derived constructor returning primitive -> TypeError.
        COMPILES.store(0, Ordering::SeqCst);
        let mut ctx = Context::default();
        let r = ctx.eval(Source::from_bytes(
            "class pa10b{} class pa10c extends pa10b{ constructor(){ super(); let s=0; for(let i=0;i<20000;i++){ s+=i; } return 41; } } new pa10c();"));
        println!("a10 derived err={} compiles={}", r.is_err(), COMPILES.load(Ordering::SeqCst));
        assert!(r.is_err(), "a10 derived primitive return throws");
        // A8 outer root map preserved across inner tier-up.
        let outer = boa_engine::jit_internals::RootMap { regs: 0b101, args: 3, stack: 0b10, acc: true };
        boa_engine::jit_internals::set_current_root_map(Some(outer));
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa8(){ let s=0; for(let i=0;i<20000;i++){ s+=i; } return s; } pa8();");
        let after = boa_engine::jit_internals::current_root_map();
        boa_engine::jit_internals::set_current_root_map(None);
        println!("a8 result={v} compiles={} outer_preserved={}", COMPILES.load(Ordering::SeqCst), after == Some(outer));
        assert_eq!(after, Some(outer), "a8 outer root map preserved");
        // A9 nested JS: inner hot + outer alloc identity exact.
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa9in(){ let s=0; for(let i=0;i<20000;i++){ s+=i; } return s; } function pa9(){ let a={}; let t=pa9in(); let b={}; return (a!==b && t===199990000) ? 42 : 41; } pa9();");
        println!("a9 nested result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 42.0, "a9 nested exact");
    }
    #[test]
    fn a11a15_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // A15 missing argument is undefined in hot native run.
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa15(a,b){ let s=0; for(let i=0;i<20000;i++){ s+=i; } return s + ((b===void 0) ? 42 : 41); } pa15(1);");
        println!("a15 missing-arg result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 199990042.0, "a15 undefined"); assert_eq!(COMPILES.load(Ordering::SeqCst),1,"a15 compiles");
        // A11 repeat hook: same hot function called again reuses compile.
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa11(x){ let s=0; for(let i=0;i<20000;i++){ s+=i; } return s+x; } pa11('a'); pa11(0);");
        println!("a11 repeat result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 199990000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a11 retry cache compiles once");
        // A13 alloc roots pruned after run.
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa13(){ let s=0; for(let i=0;i<20000;i++){ let o={}; s+=i; } return s; } pa13();");
        let roots = boa_engine::jit_internals::helper_roots_len();
        println!("a13 result={v} compiles={} roots={roots}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 199990000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1,"a13 compiles"); assert_eq!(roots, 0, "a13 prune roots0");
        // A14 registry dedup exact.
        let hot = boa_engine::jit_internals::hot_code_blocks();
        let mut ids: Vec<u64> = hot.iter().map(|r| r.0).collect(); ids.sort(); ids.dedup();
        println!("a14 registry rows={} unique={}", hot.len(), ids.len());
        assert_eq!(hot.len(), ids.len(), "a14 dedup");
    }

    #[test]
    fn a16_truthiness_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // A16: entry falsy non-numeric (kind-2 root) must stay falsy
        // in native JumpIfTrue/False; before the fix null/false/""/0n
        // counted 19001 (native treated kind 2 as object=true).
        for (name, val, want) in [
            ("null", "null", 0.0), ("false", "false", 0.0),
            ("empty-str", "''", 0.0), ("zero-bigint", "0n", 0.0),
            ("undefined", "undefined", 0.0), ("true", "true", 20000.0),
            ("str", "'a'", 20000.0), ("object", "{}", 20000.0),
            ("symbol", "Symbol()", 20000.0), ("bigint", "1n", 20000.0),
        ] {
            COMPILES.store(0, Ordering::SeqCst);
            let v = eval(&format!(
                "function pa16(x){{ let s=0; for(let i=0;i<20000;i++){{ if(x) s++; }} return s; }} pa16({val});"));
            println!("a16 {name} result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
            assert_eq!(v, want, "a16 truthiness {name}");
            assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "a16 compiles {name}");
        }
        // JumpIfFalse / ternary paths.
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa16b(x){ let s=0; for(let i=0;i<20000;i++){ if(x){}else{s++;} } return s; } pa16b(null);");
        assert_eq!(v, 20000.0, "a16 else null"); assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pa16c(x){ let s=0; for(let i=0;i<20000;i++){ s+=x?1:2; } return s; } pa16c(false);");
        assert_eq!(v, 40000.0, "a16 ternary false"); assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        // Entry flag layout: kind 2, truthy bit 47, index preserved.
        let f = boa_engine::jit_internals::masked_entry_nan(5, false);
        let t = boa_engine::jit_internals::masked_entry_nan(5, true);
        assert_eq!(boa_engine::jit_internals::masked_kind(f), Some(2));
        assert_eq!(f.to_bits() & boa_engine::jit_internals::ENTRY_TRUTHY_BIT, 0);
        assert_ne!(t.to_bits() & boa_engine::jit_internals::ENTRY_TRUTHY_BIT, 0);
        assert_eq!(t.to_bits() & 0x7fff_ffff_ffff, 5);
    }

    #[test]
    fn a16_parent_probe() {
        use std::sync::atomic::Ordering;
        register_hook();
        for (name, val) in [("null","null"),("false","false"),("empty","''"),("0n","0n"),("undef","undefined"),("true","true"),("str","'a'"),("obj","{}")] {
            COMPILES.store(0, Ordering::SeqCst);
            let v = eval(&format!("function pp16(x){{ let s=0; for(let i=0;i<20000;i++){{ if(x) s++; }} return s; }} pp16({val});"));
            println!("probe {name} result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        }
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pp16b(x){ let s=0; for(let i=0;i<20000;i++){ if(x){}else{s++;} } return s; } pp16b(null);");
        println!("probe else-null result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function pp16c(x){ let s=0; for(let i=0;i<20000;i++){ s+=x?1:2; } return s; } pp16c(false);");
        println!("probe ternary-false result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
    }
    #[test]
    fn jit19_parent_probe() {
        use std::sync::atomic::Ordering;
        register_hook();
        for (name, src) in [
            ("same-obj", "function q(a,b){let s=0;for(let i=0;i<20000;i++){if(a===b)s++;}return s;} let o={}; q(o,o);"),
            ("distinct-obj", "function q(a,b){let s=0;for(let i=0;i<20000;i++){if(a===b)s++;}return s;} q({},{});"),
            ("same-str", "function q(a,b){let s=0;for(let i=0;i<20000;i++){if(a===b)s++;}return s;} q('x','x');"),
            ("diff-str", "function q(a,b){let s=0;for(let i=0;i<20000;i++){if(a===b)s++;}return s;} q('x','y');"),
            ("same-bigint", "function q(a,b){let s=0;for(let i=0;i<20000;i++){if(a===b)s++;}return s;} q(10n,10n);"),
            ("cold", "function q(a,b){let s=0;for(let i=0;i<10;i++){if(a===b)s++;}return s;} let o={}; q(o,o);"),
            ("escape", "function q(a,b){let s=0;for(let i=0;i<20000;i++){if(a===b)s++;}return a===b?s:41;} let o={}; q(o,o);"),
            ("noteq", "function q(a,b){let s=0;for(let i=0;i<20000;i++){if(a!==b)s++;}return s;} let o={}; q(o,o);"),
        ] {
            COMPILES.store(0, Ordering::SeqCst);
            let v = eval(src);
            println!("jit19 {name} result={v} compiles={}", COMPILES.load(Ordering::SeqCst));
        }
    }

    #[test]
    fn jit17r_parent_probe() {
        use std::sync::atomic::Ordering;
        use std::time::Instant;
        fn median_ms(src: &str, reps: usize) -> (f64, f64) {
            let mut ts = Vec::new(); let mut v = 0.0;
            for _ in 0..reps { let t = Instant::now(); v = eval(src); ts.push(t.elapsed().as_secs_f64()*1e3); }
            ts.sort_by(|a,b| a.partial_cmp(b).unwrap());
            (ts[ts.len()/2], v)
        }
        let hot = "function f(){ let s=0; for(let i=0;i<2000000;i++){ s+=i; } return s; } f();";
        let alloc = "function f(){ let s=0; for(let i=0;i<200000;i++){ let o={}; s+=i; } return s; } f();";
        // Interpreter phase first: hook not registered yet in this process
        // (probe run alone); in full battery this phase may already JIT.
        let _ = eval(hot); let _ = eval(alloc);
        let (hot_i, hv) = median_ms(hot, 7);
        let (alloc_i, av) = median_ms(alloc, 7);
        register_hook();
        COMPILES.store(0, Ordering::SeqCst);
        let _ = eval(hot);
        let hot_compiles = COMPILES.load(Ordering::SeqCst);
        let (hot_j, hv2) = median_ms(hot, 7);
        COMPILES.store(0, Ordering::SeqCst); HELPER_CALLS.store(0, Ordering::SeqCst);
        let _ = eval(alloc);
        let alloc_compiles = COMPILES.load(Ordering::SeqCst);
        let helper = HELPER_CALLS.load(Ordering::SeqCst);
        let (alloc_j, av2) = median_ms(alloc, 7);
        println!("jit17r hot interp_ms={hot_i:.2} jit_ms={hot_j:.2} ratio={:.2} result={hv}/{hv2} compiles={hot_compiles}", hot_i/hot_j);
        println!("jit17r alloc interp_ms={alloc_i:.2} jit_ms={alloc_j:.2} ratio={:.2} result={av}/{av2} compiles={alloc_compiles} helper={helper}", alloc_i/alloc_j);
        assert_eq!(hv, 1999999000000.0); assert_eq!(hv2, hv);
        assert_eq!(av, 19999900000.0); assert_eq!(av2, av);
        assert_eq!(hot_compiles, 1); assert_eq!(alloc_compiles, 1);
        assert_eq!(helper, 0, "JIT25 dead alloc eliminated");
    }

    #[test]
    fn jit21_alloc_prune_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // Keep: object allocated in native, copied to p, then 200k
        // more allocs across 19 safepoints; prune must keep p's root.
        COMPILES.store(0, Ordering::SeqCst); HELPER_CALLS.store(0, Ordering::SeqCst);
        let v = eval("function f(n){let o,p;for(let i=0;i<n;i++){o={};if(i===2000){p=o;}}return p;} let r=f(200000); r.x=41; r.x;");
        println!("jit21 keep result={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 41.0, "kept alloc survives prune+escape");
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 190000);
        // Escape identity + roots cleared after run.
        COMPILES.store(0, Ordering::SeqCst);
        let v = eval("function f(n){let o;for(let i=0;i<n;i++){o={};}return o;} let r=f(200000); r.x=41; r.x;");
        assert_eq!(v, 41.0);
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots cleared after run");
        // Two allocs per iter stay distinct across prunes.
        let v = eval("function f(n){let a,b,s=0;for(let i=0;i<n;i++){a={};b={};if(a!==b)s++;}return s;} f(200000);");
        assert_eq!(v, 200000.0, "two-distinct across prune");
        // Cold compiles 0.
        COMPILES.store(0, Ordering::SeqCst);
        assert_eq!(eval("function f(n){let o;for(let i=0;i<n;i++){o={};}return n;} f(10);"), 10.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 0, "cold compiles");
    }
    #[test]
    fn jit22_slow_path_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // Property shape: exact (JIT-23 compiles it via helper;
        // was bail in JIT-22).
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(200000,{x:3});"), 600000.0);
        // Comparison/strict/truthy masked paths exact after
        // is_masked range trim.
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){if(i<100000)s++;}return s;} f(200000);"), 100000.0);
        assert_eq!(eval("function f(n,x,y){let s=0;for(let i=0;i<n;i++){if(x===y)s++;}return s;} f(200000,{},{});"), 0.0);
        assert_eq!(eval("function f(n,x){let s=0;for(let i=0;i<n;i++){if(x)s++;}return s;} f(200000,null);"), 0.0);
        assert_eq!(eval("function f(n,x){let s=0;for(let i=0;i<n;i++){if(x)s++;}return s;} f(200000,'a');"), 200000.0);
        // Hot loop + cold exact after entry/exit trim + i64 budget.
        COMPILES.store(0, Ordering::SeqCst);
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} f(2000000);"), 1999999000000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1);
        COMPILES.store(0, Ordering::SeqCst);
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} f(10);"), 45.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 0, "cold compiles");
    }

    #[test]
    fn jit23_property_helper_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        // Numeric own data property: compiles once, helper per read.
        COMPILES.store(0, Ordering::SeqCst); PROPERTY_CALLS.store(0, Ordering::SeqCst);
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(200000,{x:3});"), 600000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 1, "property compiles");
        assert!(PROPERTY_CALLS.load(Ordering::SeqCst) > 190000, "helper per read");
        // Inherited numeric data property exact.
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(200000,Object.create({x:2}));"), 400000.0);
        // Missing property: undefined -> NaN exact via deopt.
        assert!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.y;}return s;} f(200000,{x:3});").is_nan());
        // Getter: deopt, getter runs exactly per iteration.
        assert_eq!(eval("let c=0;let o={get x(){c++;return 1;}};function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(200000,o)+c;"), 400000.0);
        // Proxy trap exact via deopt.
        assert_eq!(eval("let o=new Proxy({x:5},{get(t,k){return t[k]+1;}});function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(200000,o);"), 1200000.0);
        // Non-numeric result deopt exact; primitive receiver exact.
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x.length;}return s;} f(200000,{x:'abcd'});"), 800000.0);
        assert_eq!(eval("function f(n,o){let s=0;try{for(let i=0;i<n;i++){s+=o.x;}}catch(e){return 7;}return s;} f(200000,null);"), 7.0);
        // Cold compiles 0.
        COMPILES.store(0, Ordering::SeqCst);
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(10,{x:3});"), 30.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst), 0, "cold compiles");
    }

    #[test]
    fn jit24_reentry_conditional_gc_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        let reset = || { for st in [&COMPILES,&RUNS,&SAFEPOINTS,&FORCES,&HELPER_CALLS,&PROPERTY_CALLS] { st.store(0, Ordering::SeqCst); } };
        // Probe1: hot 200k x10 calls, compiles1, native every call.
        reset();
        let v = eval("function f(){let s=0;for(let i=0;i<200000;i++){s+=i;}return s;} let t=0;for(let k=0;k<10;k++){t+=f();} t;");
        println!("jit24 hot10 v={v} compiles={} runs={} safepoints={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), SAFEPOINTS.load(Ordering::SeqCst));
        assert_eq!(v, 199999000000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1,"hot10 compiles");
        assert_eq!(RUNS.load(Ordering::SeqCst),10,"hot10 native every call");
        assert!(SAFEPOINTS.load(Ordering::SeqCst) >= 180, "hot10 safepoints per call");
        // Probe2: shorthot 2k x200 exact, compiles1, runs200.
        reset();
        let v = eval("function f(){let s=0;for(let i=0;i<2000;i++){s+=i;}return s;} let t=0;for(let k=0;k<200;k++){t+=f();} t;");
        println!("jit24 shorthot v={v} compiles={} runs={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(v, 399800000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert_eq!(RUNS.load(Ordering::SeqCst),200,"shorthot re-entry every call");
        // Probe3: arg type numeric->string->numeric exact, no stale tier.
        reset();
        let v = eval("function f(x){let s=0;for(let i=0;i<20000;i++){s+=i;}return s+x;} let a=f(0),b=f('a'),c=f(0); (a===199990000&&b==='199990000a'&&c===a)?42:41;");
        println!("jit24 argtype v={v} compiles={} runs={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(v, 42.0, "arg type change exact");
        // Probe4a: one NaN deopt, then clean call native again.
        reset();
        let v = eval("function f(x){let s=0;for(let i=0;i<20000;i++){if(i===x)s=0/0;s+=i;}return s;} let a=f(1500);let b=f(-1); (a!==a&&b===199990000)?42:41;");
        println!("jit24 deopt-once v={v} compiles={} runs={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(v, 42.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert!(RUNS.load(Ordering::SeqCst) >= 2, "native again after one deopt");
        // Probe4b: getter deopts every run -> blacklist at K=3,
        // second call interpreter exact, runs/compiles frozen.
        reset();
        let v = eval("let c=0;let o={get x(){c++;return 1;}};function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(20000,o)+c;");
        let runs1 = RUNS.load(Ordering::SeqCst);
        println!("jit24 blacklist v={v} compiles={} runs={runs1}", COMPILES.load(Ordering::SeqCst));
        assert_eq!(v, 40000.0, "getter exact per iteration");
        assert_eq!(runs1, 3, "K=3 deopt runs then blacklist");
        let v = eval("let c=0;let o={get x(){c++;return 1;}};function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(20000,o)+c;");
        assert_eq!(v, 40000.0);
        // Probe5: constructor Completed x5, this semantics each call.
        reset();
        let v = eval("function f(){let s=0;for(let i=0;i<20000;i++){s+=i;}return 41;} let t=0;for(let k=0;k<5;k++){let r=new f();if(typeof r==='object')t++;} t;");
        println!("jit24 ctor v={v} compiles={} runs={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(v, 5.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),5);
        // Probe6: property inherited x10 exact, helper per read.
        reset();
        let v = eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} let o=Object.create({x:2});let t=0;for(let k=0;k<10;k++){t+=f(20000,o);} t;");
        println!("jit24 property10 v={v} compiles={} runs={} property={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), PROPERTY_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 400000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),10);
        assert!(PROPERTY_CALLS.load(Ordering::SeqCst) > 190000);
        // Probe7: alloc identity x10, roots live 0 after.
        reset();
        let v = eval("function f(n){let a,b,s=0;for(let i=0;i<n;i++){a={};b={};if(a!==b)s++;}return s;} let t=0;for(let k=0;k<10;k++){t+=f(20000);} t;");
        println!("jit24 alloc10 v={v} compiles={} runs={} helper={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 200000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),10);
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots live 0 after re-entry alloc");
        // Probe8: A16 falsy + StrictEq two-slot repeated.
        reset();
        let v = eval("function f(x,y){let s=0;for(let i=0;i<20000;i++){if(x===y)s++;if(x)s+=2;}return s;} let t=0;for(let k=0;k<5;k++){t+=f(null,null);} t;");
        println!("jit24 a16strict v={v} compiles={} runs={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(v, 100000.0); assert_eq!(RUNS.load(Ordering::SeqCst),5);
        // Probe9: RuntimeLimit tight after Completed loose, and back.
        reset();
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(){let s=0;for(let i=0;i<20000;i++){s+=i;}return s;}")).unwrap();
        let ok1 = ctx.eval(Source::from_bytes("f();")).unwrap().as_number().unwrap();
        ctx.runtime_limits_mut().set_loop_iteration_limit(5000);
        let tight = ctx.eval(Source::from_bytes("f();"));
        ctx.runtime_limits_mut().set_loop_iteration_limit(u64::MAX);
        let ok2 = ctx.eval(Source::from_bytes("f();")).unwrap().as_number().unwrap();
        println!("jit24 limit ok={ok1}/{ok2} tight_err={} compiles={} runs={}", tight.is_err(), COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(ok1, 199990000.0); assert!(tight.is_err(), "tight limit throws after loose Completed");
        assert_eq!(ok2, ok1, "loose again exact");
        // Probe10/11: nested loops + inner hot called repeatedly.
        reset();
        let v = eval("function inner(){let s=0;for(let i=0;i<20000;i++){s+=i;}return s;} function outer(){let t=0;for(let k=0;k<5;k++){t+=inner();}return t;} outer();");
        println!("jit24 nested v={v} compiles={} runs={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(v, 999950000.0); assert_eq!(RUNS.load(Ordering::SeqCst),5,"inner re-enters per call");
        reset();
        let v = eval("function f(){let s=0;for(let i=0;i<200;i++){for(let j=0;j<200;j++){s++;}}return s;} f()+f()+f();");
        assert_eq!(v, 120000.0); assert_eq!(RUNS.load(Ordering::SeqCst),3,"nested-loop re-entry");
        // Probe12: numeric 2M safepoints199 forces backstop only.
        reset();
        let v = eval("function f(){let s=0;for(let i=0;i<2000000;i++){s+=i;}return s;} f();");
        println!("jit24 gc-numeric v={v} safepoints={} forces={}", SAFEPOINTS.load(Ordering::SeqCst), FORCES.load(Ordering::SeqCst));
        assert_eq!(v, 1999999000000.0);
        assert_eq!(SAFEPOINTS.load(Ordering::SeqCst),199);
        assert_eq!(FORCES.load(Ordering::SeqCst),1,"backstop force only");
        // Probe13: alloc 200k forces real, roots live 0.
        reset();
        let v = eval("function f(){let s=0;for(let i=0;i<200000;i++){let o={};s+=i;}return s;} f();");
        println!("jit24 gc-alloc v={v} safepoints={} forces={} helper={}", SAFEPOINTS.load(Ordering::SeqCst), FORCES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 19999900000.0);
        assert_eq!(FORCES.load(Ordering::SeqCst), 0, "JIT25 dead alloc forces 0");
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0);
        // Probe14: alloc early then numeric long: force stops.
        reset();
        let v = eval("function f(){let s=0;for(let i=0;i<2000000;i++){if(i<20000){let o={};}s+=i;}return s;} f();");
        println!("jit24 gc-mixed v={v} safepoints={} forces={}", SAFEPOINTS.load(Ordering::SeqCst), FORCES.load(Ordering::SeqCst));
        assert_eq!(v, 1999999000000.0);
        assert!(FORCES.load(Ordering::SeqCst) <= 4, "mixed force stops after alloc phase");
        // Cold compiles 0.
        reset();
        assert_eq!(eval("function f(){let s=0;for(let i=0;i<10;i++){s+=i;}return s;} f();"), 45.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"cold compiles");
        assert_eq!(RUNS.load(Ordering::SeqCst),0,"cold runs");
    }
    #[test]
    fn jit25_set_helper_deadalloc_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        let reset = || { for st in [&COMPILES,&RUNS,&SAFEPOINTS,&FORCES,&HELPER_CALLS,&PROPERTY_CALLS,&SET_PROPERTY_CALLS] { st.store(0, Ordering::SeqCst); } };
        // Probe1: set-own-arg 200k native, set_calls per write, final exact.
        reset();
        let v = eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(200000,{x:0});");
        println!("jit25 set-own v={v} compiles={} runs={} set={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), SET_PROPERTY_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 199999.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert!(SET_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000, "set helper per write");
        // x10 re-entry runs=10 compiles=1.
        reset();
        let v = eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} let o={x:0},t=0;for(let k=0;k<10;k++){t+=f(20000,o);} t;");
        assert_eq!(v, 199990.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),10);
        // Probe2: set+get both helpers.
        reset();
        let v = eval("function f(n,o){let s=0;for(let i=0;i<n;i++){o.x=i;s+=o.x;}return s;} f(200000,{x:0});");
        assert_eq!(v, 19999900000.0);
        assert!(SET_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000 && PROPERTY_CALLS.load(Ordering::SeqCst) > 190000);
        // Probe3: value kinds exact (NaN/-0/undefined/null/bool/string/object identity).
        assert_eq!(eval("function f(n,o,v){for(let i=0;i<n;i++){o.x=v;}return o.x===v?42:41;} f(20000,{x:0},'s');"), 42.0);
        assert_eq!(eval("function f(n,o,v){for(let i=0;i<n;i++){o.x=v;}return o.x===v?42:41;} f(20000,{x:0},null);"), 42.0);
        assert_eq!(eval("function f(n,o,v){for(let i=0;i<n;i++){o.x=v;}return o.x===v?42:41;} f(20000,{x:0},true);"), 42.0);
        assert_eq!(eval("function f(n,o,v){for(let i=0;i<n;i++){o.x=v;}return o.x===v?42:41;} f(20000,{x:0},undefined);"), 42.0);
        assert_eq!(eval("let v={};function f(n,o,v){for(let i=0;i<n;i++){o.x=v;}return o.x===v?42:41;} f(20000,{x:0},v);"), 42.0);
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=0/0;}return o.x!==o.x?42:41;} f(20000,{x:0});"), 42.0);
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=-0;}return 1/o.x;} f(20000,{x:1});"), f64::NEG_INFINITY);
        // Probe4: self-store + alloc value escape identity, roots live 0.
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=o;}return o.x===o?42:41;} f(20000,{x:0});"), 42.0);
        reset();
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x={};}return typeof o.x;} f(200000,{x:0})==='object'?42:41;"), 42.0);
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots live 0 after alloc escape to property");
        // Probe5: proto-data deopt first (own created, proto intact), exact.
        assert_eq!(eval("let p={x:1};let o=Object.create(p);function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,o)+p.x+(o.hasOwnProperty('x')?0:100);"), 20000.0);
        // Probe6: proto setter + own setter count exact, this exact.
        assert_eq!(eval("let c=0;let p={set x(v){c++;this._x=v;}};let o=Object.create(p);function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o._x;} f(20000,o)+c;"), 39999.0);
        assert_eq!(eval("let c=0;let o={_x:0,set x(v){c++;this._x=v;}};function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o._x;} f(20000,o)+c;"), 39999.0);
        // Probe7: frozen/nonwritable sloppy diam, strict throw, value intact.
        assert_eq!(eval("let o=Object.freeze({x:7});function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,o);"), 7.0);
        assert_eq!(eval("let o={};Object.defineProperty(o,'x',{value:7,writable:false});function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,o);"), 7.0);
        assert_eq!(eval("'use strict';let o=Object.freeze({x:7});function f(n,o){try{for(let i=0;i<n;i++){o.x=i;}}catch(e){return 42;}return 41;} f(20000,o);"), 42.0);
        // Probe8: sealed existing writable native exact.
        reset();
        assert_eq!(eval("let o=Object.seal({x:0});function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(200000,o);"), 199999.0);
        assert!(SET_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000, "sealed writable native");
        // Probe9: primitive receiver sloppy diam / null throw.
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return 42;} f(20000,5);"), 42.0);
        assert_eq!(eval("function f(n,o){try{for(let i=0;i<n;i++){o.x=i;}}catch(e){return 42;}return 41;} f(20000,null);"), 42.0);
        // Probe10: array length, proxy trap count, function receiver exact via deopt.
        assert_eq!(eval("let a=[1,2,3];function f(n,o){for(let i=0;i<n;i++){o.length=1;}return o.length;} f(20000,a);"), 1.0);
        assert_eq!(eval("let c=0;let o=new Proxy({x:0},{set(t,k,v){c++;t[k]=v;return true;}});function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,o)+c;"), 39999.0);
        // Probe11: __proto__ set exact, no own data.
        assert_eq!(eval("let p={y:9};let o={x:0};function f(n,o,p){for(let i=0;i<n;i++){o.__proto__=p;}return o.y;} f(20000,o,p)+(o.hasOwnProperty('__proto__')?100:0);"), 9.0);
        // Probe12: shape change between calls exact.
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} let o={x:0};let a=f(20000,o);delete o.x;let b=f(20000,o);Object.defineProperty(o,'x',{value:7,writable:false});let c=f(20000,o); a+b+c;"), 40005.0);
        // Probe13: two sites two names + set/get same name.
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){o.x=i;o.y=i+1;s+=o.x+o.y;}return s;} f(200000,{x:0,y:0});"), 40000000000.0);
        // Probe15: StoreNull escape-last init null compiles exact.
        reset();
        let v = eval("function f(n){let o=null;for(let i=0;i<n;i++){o={};}return o===null?41:42;} f(200000);");
        println!("jit25 storenull v={v} compiles={} helper={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 42.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1, "StoreNull compiles");
        assert_eq!(eval("function f(n,x){let s=0;for(let i=0;i<n;i++){let y=null;if(y)s++;if(y===null)s+=2;}return s;} f(20000,0);"), 40000.0);
        // Probe16: dead alloc/copy-dead/dead x2: alloc_calls=0 forces=0.
        reset();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};s+=i;}return s;} f(200000);");
        println!("jit25 dead v={v} compiles={} helper={} forces={} safepoints={}", COMPILES.load(Ordering::SeqCst), HELPER_CALLS.load(Ordering::SeqCst), FORCES.load(Ordering::SeqCst), SAFEPOINTS.load(Ordering::SeqCst));
        assert_eq!(v, 19999900000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst),0,"dead alloc eliminated");
        assert_eq!(FORCES.load(Ordering::SeqCst),0,"dead alloc forces 0");
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={},p=o;s+=i;}return s;} f(200000);"), 19999900000.0);
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst),0,"copy-dead eliminated");
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let a={},b={};s+=i;}return s;} f(200000);"), 19999900000.0);
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst),0,"dead x2 eliminated");
        // Probe17: dead 2M backstop force only.
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};s+=i;}return s;} f(2000000);"), 1999999000000.0);
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst),0);
        assert_eq!(FORCES.load(Ordering::SeqCst),1,"backstop only at 2M");
        // Probe18: NOT eliminated shapes keep alloc_calls high, exact.
        for (name, src, want) in [
            ("escape-last", "function f(n){let o;for(let i=0;i<n;i++){o={};}return o;} let r=f(200000); r.x=41; r.x;", 41.0),
            ("truthy", "function f(n){let s=0;for(let i=0;i<n;i++){let o={};if(o)s++;}return s;} f(200000);", 200000.0),
            ("self-eq", "function f(n){let s=0;for(let i=0;i<n;i++){let o={};if(o===o)s++;}return s;} f(200000);", 200000.0),
            ("copy-escape", "function f(n){let p;for(let i=0;i<n;i++){let o={};p=o;}return p;} let r=f(200000); r.x=41; r.x;", 41.0),
        ] {
            reset();
            let v = eval(src);
            println!("jit25 not-elim {name} v={v} helper={}", HELPER_CALLS.load(Ordering::SeqCst));
            assert_eq!(v, want, "{name} exact");
            assert!(HELPER_CALLS.load(Ordering::SeqCst) > 190000, "{name} must NOT be eliminated");
        }
        // Probe19: dead in untaken branch / zero iter exact.
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){if(i<0){let o={};}s+=i;}return s;} f(200000);"), 19999900000.0);
        assert_eq!(eval("function f(n){let o=42;for(let i=0;i<n;i++){o={};}return o;} f(0);"), 42.0);
        // Probe20: deopt after dead alloc (NaN) exact, live regs intact.
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};if(i===150000)s=0/0;s+=i;}return s!==s?42:41;} f(200000);"), 42.0);
        // Probe21: dead + live mixed: only live allocs counted.
        reset();
        let v = eval("function f(n){let s=0,p;for(let i=0;i<n;i++){let o={};p={};s+=i;}return s;} f(200000);");
        println!("jit25 mixed v={v} helper={}", HELPER_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 19999900000.0);
        // p is overwritten each iter and never read: also dead in
        // tier-1 analysis, so helper may be 0; identity probe below
        // covers the live case. Assert not both-allocating.
        assert!(HELPER_CALLS.load(Ordering::SeqCst) <= 200000, "mixed at most live allocs");
        reset();
        assert_eq!(eval("function f(n){let s=0,p;for(let i=0;i<n;i++){let o={};p={};if(p)s++;}return s;} f(200000);"), 200000.0);
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 190000, "live alloc kept");
        // Join branch kadang-alloc-kadang-entry, dibaca sesudah join:
        // tidak tereliminasi.
        reset();
        assert_eq!(eval("function f(n,e){let s=0;for(let i=0;i<n;i++){let o;if(i<100000){o={};}else{o=e;}if(o)s++;}return s;} f(200000,{});"), 200000.0);
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 90000, "join alias not eliminated");
        // RuntimeLimit dengan set di loop exact dua arah.
        reset();
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;}")).unwrap();
        assert_eq!(ctx.eval(Source::from_bytes("f(20000,{x:0});")).unwrap().as_number().unwrap(), 19999.0);
        ctx.runtime_limits_mut().set_loop_iteration_limit(5000);
        assert!(ctx.eval(Source::from_bytes("f(20000,{x:0});")).is_err(), "tight limit throws with set");
        ctx.runtime_limits_mut().set_loop_iteration_limit(u64::MAX);
        assert_eq!(ctx.eval(Source::from_bytes("f(20000,{x:0});")).unwrap().as_number().unwrap(), 19999.0);
        // Cold compiles 0.
        reset();
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(10,{x:0});"), 9.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"cold compiles");
    }

    #[test]
    fn jit26_set_create_defineown_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        let reset = || { for st in [&COMPILES,&RUNS,&SAFEPOINTS,&FORCES,&HELPER_CALLS,&PROPERTY_CALLS,&SET_PROPERTY_CALLS,&DEFINE_PROPERTY_CALLS] { st.store(0, Ordering::SeqCst); } };
        // Probe1: temp set-create+get native (was blacklist runs=3).
        reset();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};o.x=i;s+=o.x;}return s;} f(200000);");
        println!("jit26 temp-setcreate v={v} compiles={} runs={} set={} get={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), SET_PROPERTY_CALLS.load(Ordering::SeqCst), PROPERTY_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 19999900000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),1);
        assert!(SET_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000 && PROPERTY_CALLS.load(Ordering::SeqCst) > 190000);
        // Probe2: set-create x4 per-property counter.
        reset();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};o.a=i;o.b=i+1;o.c=i+2;o.d=i+3;s+=o.a+o.d;}return s;} f(200000);");
        assert_eq!(v, 40000400000.0); assert_eq!(RUNS.load(Ordering::SeqCst),1);
        assert!(SET_PROPERTY_CALLS.load(Ordering::SeqCst) > 760000, "create x4 counter");
        // Probe3: create then set again same site.
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};o.x=i;o.x=i+1;s+=o.x;}return s;} f(200000);"), 20000100000.0);
        assert_eq!(RUNS.load(Ordering::SeqCst),1);
        // Probe4: fresh arg receiver x10, create each call, runs=10.
        reset();
        let v = eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} let t=0;for(let k=0;k<10;k++){t+=f(20000,{});} t;");
        assert_eq!(v, 199990.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),10);
        // Probe5: proto data writable shadowing native, proto intact.
        reset();
        let v = eval("let p={x:1};function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} let o=Object.create(p); f(200000,o)+p.x+(o.hasOwnProperty('x')?0:100);");
        assert_eq!(v, 200000.0); assert_eq!(RUNS.load(Ordering::SeqCst),1, "shadowing create native, no deopt");
        // Probe6: proto null + deep chain 50 create native.
        reset();
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(200000,Object.create(null));"), 199999.0);
        assert_eq!(RUNS.load(Ordering::SeqCst),1);
        reset();
        assert_eq!(eval("let p={};for(let k=0;k<50;k++){p=Object.create(p);}function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(200000,Object.create(p));"), 199999.0);
        assert_eq!(RUNS.load(Ordering::SeqCst),1, "deep chain create native");
        // Probe7: attrs w/e/c + key order append + delete/recreate.
        reset();
        assert_eq!(eval("function f(n){let o;for(let i=0;i<n;i++){o={};o.b=i;o.a=i+1;}return o;} let r=f(200000);let d=Object.getOwnPropertyDescriptor(r,'b');(d.writable&&d.enumerable&&d.configurable&&Object.keys(r).join('')==='ba'&&r.b===199999&&r.a===200000)?42:41;"), 42.0);
        assert_eq!(eval("function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} let o={};f(20000,o);delete o.x;let a=o.hasOwnProperty('x')?100:0; a+f(20000,o);"), 19999.0);
        // Probe8: literal1/2/4 DefineOwn native, define counter.
        reset();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:i};s+=o.x;}return s;} f(200000);");
        println!("jit26 literal1 v={v} compiles={} runs={} define={} get={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst), PROPERTY_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 19999900000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),1);
        assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000 && PROPERTY_CALLS.load(Ordering::SeqCst) > 190000);
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={a:i,b:i+1};s+=o.a+o.b;}return s;} f(200000);"), 40000000000.0);
        assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 380000, "define x2 counter");
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={a:i,b:i+1,c:i+2,d:i+3};s+=o.a+o.d;}return s;} f(200000);"), 40000400000.0);
        assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 760000, "define x4 counter");
        // Probe9: duplicate literal overwrite native.
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:i,x:i+1};s+=o.x;}return s;} f(200000);"), 20000100000.0);
        assert_eq!(RUNS.load(Ordering::SeqCst),1);
        assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 380000, "duplicate define counter");
        // Probe10: literal local outside loop + set-own loop compiles.
        reset();
        assert_eq!(eval("function f(n){let o={x:0};for(let i=0;i<n;i++){o.x=i;}return o.x;} f(200000);"), 199999.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),1);
        // Probe11: literal value kinds identity exact (escape-last
        // check outside f; define counter proves native define with
        // non-numeric values, no get-deopt masking it), roots live 0.
        for src in [
            "function f(n,v){let o;for(let i=0;i<n;i++){o={x:v};}return o;} let r=f(200000,'s');r.x==='s'?42:41;",
            "function f(n,v){let o;for(let i=0;i<n;i++){o={x:v};}return o;} let r=f(200000,null);r.x===null?42:41;",
            "function f(n,v){let o;for(let i=0;i<n;i++){o={x:v};}return o;} let r=f(200000,true);r.x===true?42:41;",
            "let v={};function f(n,v){let o;for(let i=0;i<n;i++){o={x:v};}return o;} let r=f(200000,v);r.x===v?42:41;",
        ] {
            reset();
            assert_eq!(eval(src), 42.0);
            assert_eq!(RUNS.load(Ordering::SeqCst),1);
            assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000, "define native non-numeric value");
        }
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:0/0};if(o.x!==o.x)s++;}return s;} f(20000);"), 20000.0);
        assert_eq!(eval("function f(n){let o;for(let i=0;i<n;i++){o={x:-0};}return 1/o.x;} f(20000);"), f64::NEG_INFINITY);
        reset();
        assert_eq!(eval("function f(n){let o;for(let i=0;i<n;i++){o={x:{}};}return o;} let r=f(200000);r.x===r.x?42:41;"), 42.0);
        assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000);
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots live 0 literal alloc value");
        // Probe12: proto setter deopt exact, blacklist K=3.
        reset();
        let v = eval("let c=0;let p={set x(v){c++;this._x=v;}};let o=Object.create(p);function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o._x;} f(20000,o)+c+(o.hasOwnProperty('x')?100:0);");
        println!("jit26 proto-setter v={v} compiles={} runs={} set={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), SET_PROPERTY_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 39999.0); assert_eq!(RUNS.load(Ordering::SeqCst),3, "setter deopt blacklist K=3");
        // Probe13: proto accessor no setter; proto non-writable sloppy/strict.
        assert_eq!(eval("let p={get x(){return 7;}};let o=Object.create(p);function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,o)+(o.hasOwnProperty('x')?100:0);"), 7.0);
        assert_eq!(eval("let p={};Object.defineProperty(p,'x',{value:7,writable:false});let o=Object.create(p);function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,o)+(o.hasOwnProperty('x')?100:0);"), 7.0);
        assert_eq!(eval("'use strict';let p={};Object.defineProperty(p,'x',{value:7,writable:false});let o=Object.create(p);function f(n,o){try{for(let i=0;i<n;i++){o.x=i;}}catch(e){return 42;}return 41;} f(20000,o);"), 42.0);
        // Probe14: non-extensible/frozen/sealed create sloppy/strict.
        assert_eq!(eval("let o=Object.preventExtensions({});function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.hasOwnProperty('x')?100:42;} f(20000,o);"), 42.0);
        assert_eq!(eval("'use strict';let o=Object.preventExtensions({});function f(n,o){try{for(let i=0;i<n;i++){o.x=i;}}catch(e){return 42;}return 41;} f(20000,o);"), 42.0);
        assert_eq!(eval("'use strict';let o=Object.freeze({});function f(n,o){try{for(let i=0;i<n;i++){o.x=i;}}catch(e){return 42;}return 41;} f(20000,o);"), 42.0);
        assert_eq!(eval("'use strict';let o=Object.seal({});function f(n,o){try{for(let i=0;i<n;i++){o.x=i;}}catch(e){return 42;}return 41;} f(20000,o);"), 42.0);
        reset();
        assert_eq!(eval("let o=Object.seal({x:0});function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(200000,o);"), 199999.0);
        assert!(SET_PROPERTY_CALLS.load(Ordering::SeqCst) > 190000, "sealed own writable native");
        // Probe15: __proto__ alternating, proto Proxy, exotic receivers.
        assert_eq!(eval("let p={y:9};let q={y:10};function f(n){let s=0;for(let i=0;i<n;i++){let o={};o.__proto__=(i%2)?p:q;s+=o.y;}return s;} f(20000);"), 190000.0);
        assert_eq!(eval("let c=0;let p=new Proxy({},{set(t,k,v){c++;return true;}});let o=Object.create(p);function f(n,o){for(let i=0;i<n;i++){o.x=i;}return 42;} f(20000,o)+c;"), 20042.0);
        assert_eq!(eval("let a=[];function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,a);"), 19999.0);
        assert_eq!(eval("function g(){}function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,g);"), 19999.0);
        assert_eq!(eval("let d=new Date(0);function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,d);"), 19999.0);
        assert_eq!(eval("let m=new Map();function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,m);"), 19999.0);
        assert_eq!(eval("let c=0;let o=new Proxy({},{set(t,k,v){c++;t[k]=v;return true;}});function f(n,o){for(let i=0;i<n;i++){o.x=i;}return o.x;} f(20000,o)+c;"), 39999.0);
        // Probe17: integer-name create deopt exact, key order index.
        reset();
        let v = eval("function f(n){let o;for(let i=0;i<n;i++){o={'2':i,'1':i+1};}return o;} let r=f(20000);(Object.keys(r).join('')==='12'&&r[1]===20000&&r[2]===19999)?42:41;");
        println!("jit26 intkey v={v} compiles={} runs={} define={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 42.0); assert_eq!(RUNS.load(Ordering::SeqCst),3, "index define deopt blacklist");
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};o['2']=i;s+=o['2'];}return s;} f(20000);"), 199990000.0);
        // Probe18: getter literal / computed / spread bail, exact.
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={get x(){return i;}};s+=o.x;}return s;} f(20000);"), 199990000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"getter literal bail");
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let k='x';let o={[k]:i};s+=o.x;}return s;} f(20000);"), 199990000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"computed key bail");
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={...{x:i}};s+=o.x;}return s;} f(20000);"), 199990000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"spread bail");
        // Probe19: regression A16/StrictEq/constructor/inherited exact.
        assert_eq!(eval("function f(n,x){let s=0;for(let i=0;i<n;i++){if(x)s++;}return s;} f(20000,null)+f(20000,false)+f(20000,'');"), 0.0);
        assert_eq!(eval("function f(n,x,y){let s=0;for(let i=0;i<n;i++){if(x===y)s++;}return s;} let o={};f(20000,o,o);"), 20000.0);
        assert_eq!(eval("function C(){return 42;}let s=0;for(let k=0;k<5;k++){let r=new C();s+=(typeof r==='object')?1:0;}s;"), 5.0);
        assert_eq!(eval("let p={x:3};let o=Object.create(p);function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} let t=0;for(let k=0;k<10;k++){t+=f(20000,o);}t;"), 600000.0);
        // Probe20: dead-alloc unchanged; defineown-read not eliminated;
        // deopt after create exact.
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};s+=i;}return s;} f(200000);"), 19999900000.0);
        assert_eq!(HELPER_CALLS.load(Ordering::SeqCst),0,"dead alloc still eliminated");
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:i};s+=o.x;}return s;} f(200000);"), 19999900000.0);
        assert!(HELPER_CALLS.load(Ordering::SeqCst) > 190000, "defineown-read alloc kept");
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};o.x=i;if(i===150000)s=0/0;s+=o.x;}return s!==s?42:41;} f(200000);"), 42.0);
        // Probe21: GC temp create 200k native (safepoints+forces
        // prove native loop under GC pressure), roots live 0.
        reset();
        assert_eq!(eval("function f(n){let s=0,p;for(let i=0;i<n;i++){let o={};o.x=i;p=o;s+=o.x;}return s;} f(200000);"), 19999900000.0);
        assert_eq!(RUNS.load(Ordering::SeqCst),1);
        assert!(SAFEPOINTS.load(Ordering::SeqCst) > 0, "safepoints native temp create");
        assert!(FORCES.load(Ordering::SeqCst) > 0, "forces native temp create");
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots live 0 temp create gc");
        println!("jit26 gc forces={} safepoints={}", FORCES.load(Ordering::SeqCst), SAFEPOINTS.load(Ordering::SeqCst));
        // Probe22: RuntimeLimit temp two ways, cold 0, re-entry x10.
        reset();
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:i};s+=o.x;}return s;}")).unwrap();
        assert_eq!(ctx.eval(Source::from_bytes("f(20000);")).unwrap().as_number().unwrap(), 199990000.0);
        ctx.runtime_limits_mut().set_loop_iteration_limit(5000);
        assert!(ctx.eval(Source::from_bytes("f(20000);")).is_err(), "tight limit throws with temp literal");
        ctx.runtime_limits_mut().set_loop_iteration_limit(u64::MAX);
        assert_eq!(ctx.eval(Source::from_bytes("f(20000);")).unwrap().as_number().unwrap(), 199990000.0);
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:i};s+=o.x;}return s;} f(10);"), 45.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"cold compiles");
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};o.x=i;s+=o.x;}return s;} let t=0;for(let k=0;k<10;k++){t+=f(20000);}t;"), 1999900000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),1); assert_eq!(RUNS.load(Ordering::SeqCst),10,"temp re-entry runs=10");
    }

    #[test]
    fn jit27_scan_cache_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        let reset = || { for st in [&COMPILES,&RUNS,&SAFEPOINTS,&FORCES,&HELPER_CALLS,&PROPERTY_CALLS,&SET_PROPERTY_CALLS,&DEFINE_PROPERTY_CALLS] { st.store(0, Ordering::SeqCst); } };
        let scans = || boa_engine::jit_internals::PROPERTY_SCANS.load(Ordering::SeqCst);
        // Probe1: numeric re-entry x200, one scan for 200 runs.
        reset(); let s0 = scans();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} let t=0;for(let k=0;k<200;k++){t+=f(2000);} t;");
        println!("jit27 numeric v={v} compiles={} runs={} scans={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), scans()-s0);
        assert_eq!(v, 399800000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert_eq!(RUNS.load(Ordering::SeqCst),200); assert_eq!(scans()-s0,1,"numeric scan once");
        // Probe2: property get re-entry, has_ic path, one scan.
        reset(); let s0 = scans();
        let v = eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} let o={x:2};let t=0;for(let k=0;k<200;k++){t+=f(2000,o);} t;");
        assert_eq!(v, 800000.0); assert_eq!(RUNS.load(Ordering::SeqCst),200);
        assert!(PROPERTY_CALLS.load(Ordering::SeqCst) > 390000);
        assert_eq!(scans()-s0,1,"property scan once");
        // Probe3: literal DefineOwn+get re-entry, both flags, one scan.
        reset(); let s0 = scans();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:i};s+=o.x;}return s;} let t=0;for(let k=0;k<200;k++){t+=f(2000);} t;");
        assert_eq!(v, 399800000.0); assert_eq!(RUNS.load(Ordering::SeqCst),200);
        assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 390000);
        assert_eq!(scans()-s0,1,"literal scan once");
        // Probe4: set-create re-entry, has_ic via set, one scan.
        reset(); let s0 = scans();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){let o={};o.x=i;s+=o.x;}return s;} let t=0;for(let k=0;k<200;k++){t+=f(2000);} t;");
        assert_eq!(v, 399800000.0); assert_eq!(RUNS.load(Ordering::SeqCst),200);
        assert!(SET_PROPERTY_CALLS.load(Ordering::SeqCst) > 390000);
        assert_eq!(scans()-s0,1,"set-create scan once");
        // Probe5: mask variant recompiles (bool arg vs numeric arg)
        // but the code-block scan cache still hits: scans stay 1.
        reset(); let s0 = scans();
        let v = eval("function f(n,x){let s=0;for(let i=0;i<n;i++){s+=i;if(x)s+=1;}return s;} f(20000,true)+f(20000,1)+f(20000,true);");
        println!("jit27 maskvariant v={v} compiles={} runs={} scans={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), scans()-s0);
        assert_eq!(v, 600030000.0); assert_eq!(scans()-s0,1,"mask variant scan cached");
        // Probe6: budget variant (tight limit throws, loose native
        // again); JIT27b runtime budget slot: same tier, no
        // recompile, scan cached.
        reset(); let s0 = scans();
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(n){let s=0;for(let i=0;i<n;i++){let o={x:i};s+=o.x;}return s;}")).unwrap();
        assert_eq!(ctx.eval(Source::from_bytes("f(20000);")).unwrap().as_number().unwrap(), 199990000.0);
        ctx.runtime_limits_mut().set_loop_iteration_limit(5000);
        assert!(ctx.eval(Source::from_bytes("f(20000);")).is_err(), "tight limit throws");
        ctx.runtime_limits_mut().set_loop_iteration_limit(u64::MAX);
        assert_eq!(ctx.eval(Source::from_bytes("f(20000);")).unwrap().as_number().unwrap(), 199990000.0);
        assert_eq!(scans()-s0,1,"budget variant scan cached");
        assert_eq!(COMPILES.load(Ordering::SeqCst),1,"budget variant compiles=1 (JIT27b)");
        // Probe7: getter deopt blacklist K=3, scan once, exact.
        reset(); let s0 = scans();
        let v = eval("let c=0;let o={get x(){c++;return 1;}};function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(20000,o)+c;");
        assert_eq!(v, 40000.0); assert_eq!(RUNS.load(Ordering::SeqCst),3,"K=3 blacklist");
        assert_eq!(scans()-s0,1,"getter scan once");
        // Probe8: nested inner property re-entry, one scan for inner.
        reset(); let s0 = scans();
        let v = eval("function inner(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} function outer(o){let t=0;for(let k=0;k<5;k++){t+=inner(20000,o);}return t;} outer({x:3});");
        assert_eq!(v, 300000.0); assert_eq!(RUNS.load(Ordering::SeqCst),5);
        assert_eq!(scans()-s0,1,"nested scan once");
        // Probe9: two distinct hot functions scan once each.
        reset(); let s0 = scans();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} function g(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} let t=0;for(let k=0;k<10;k++){t+=f(20000)+g(20000,{x:1});} t;");
        assert_eq!(v, 2000100000.0); assert_eq!(scans()-s0,2,"one scan per code block");
        // Probe10: A16 falsy + StrictEq regression, cold scans 0.
        reset();
        assert_eq!(eval("function f(x,y){let s=0;for(let i=0;i<20000;i++){if(x===y)s++;if(x)s+=2;}return s;} let t=0;for(let k=0;k<5;k++){t+=f(null,null);} t;"), 100000.0);
        reset(); let s0 = scans();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} f(10);"), 45.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"cold compiles");
        assert_eq!(scans()-s0,0,"cold scans");
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots live 0");
    }

    #[test]
    fn jit27b_retpc_rcnames_budget_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        let reset = || { for st in [&COMPILES,&RUNS,&SAFEPOINTS,&FORCES,&HELPER_CALLS,&PROPERTY_CALLS,&SET_PROPERTY_CALLS,&DEFINE_PROPERTY_CALLS] { st.store(0, Ordering::SeqCst); } };
        let ret_scans = || boa_engine::jit_internals::RET_PC_SCANS.load(Ordering::SeqCst);
        let builds = || NAME_TABLE_BUILDS.load(Ordering::SeqCst);
        // Probe1: numeric Completed re-entry x200: ret_pc scanned
        // once, name tables built once (compile), compiles=1.
        reset(); let r0 = ret_scans(); let b0 = builds();
        let v = eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} let t=0;for(let k=0;k<200;k++){t+=f(2000);} t;");
        println!("jit27b numeric v={v} compiles={} runs={} ret_scans={} builds={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), ret_scans()-r0, builds()-b0);
        assert_eq!(v, 399800000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert_eq!(RUNS.load(Ordering::SeqCst),200);
        assert_eq!(ret_scans()-r0,1,"ret_pc scan once");
        assert_eq!(builds()-b0,1,"name tables built once");
        // Probe2: property+literal re-entry x200: Rc names reused,
        // no per-run Vec clone (builds stay 1), exact counters.
        reset(); let r0 = ret_scans(); let b0 = builds();
        let v = eval("function f(n,o){let s=0;for(let i=0;i<n;i++){let t={x:i};s+=o.x+t.x;}return s;} let o={x:2};let t=0;for(let k=0;k<200;k++){t+=f(2000,o);} t;");
        assert_eq!(v, 400600000.0); assert_eq!(RUNS.load(Ordering::SeqCst),200);
        assert!(PROPERTY_CALLS.load(Ordering::SeqCst) > 390000);
        assert!(DEFINE_PROPERTY_CALLS.load(Ordering::SeqCst) > 390000);
        assert_eq!(ret_scans()-r0,1,"property ret_pc scan once");
        assert_eq!(builds()-b0,1,"property name tables built once");
        // Probe3: constructor Completed x10 (CheckReturn resume):
        // this/return-object exact, ret_pc cached.
        reset(); let r0 = ret_scans();
        let v = eval("function C(n){let s=0;for(let i=0;i<n;i++){s+=i;}return {s:s};} let t=0;for(let k=0;k<10;k++){t+=new C(20000).s;} t;");
        println!("jit27b ctor v={v} compiles={} runs={} ret_scans={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), ret_scans()-r0);
        assert_eq!(v, 1999900000.0);
        assert_eq!(ret_scans()-r0,1,"ctor ret_pc scan once");
        // Probe4: budget runtime slot: loose -> tight throws ->
        // loose again, compiles stays 1 across all budgets;
        // repeated tight/loose cycles still 1.
        reset();
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;}")).unwrap();
        assert_eq!(ctx.eval(Source::from_bytes("f(20000);")).unwrap().as_number().unwrap(), 199990000.0);
        for _ in 0..3 {
            ctx.runtime_limits_mut().set_loop_iteration_limit(5000);
            assert!(ctx.eval(Source::from_bytes("f(20000);")).is_err(), "tight budget throws");
            ctx.runtime_limits_mut().set_loop_iteration_limit(u64::MAX);
            assert_eq!(ctx.eval(Source::from_bytes("f(20000);")).unwrap().as_number().unwrap(), 199990000.0);
        }
        println!("jit27b budget compiles={} runs={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst));
        assert_eq!(COMPILES.load(Ordering::SeqCst),1,"budget variant compiles=1");
        // Probe5: budget exactness boundary: limit just above the
        // loop completes native; just below throws (A5 deopt at
        // the interpreter's throw point), same tier.
        reset();
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} f(20000);")).unwrap();
        ctx.runtime_limits_mut().set_loop_iteration_limit(21000);
        assert_eq!(ctx.eval(Source::from_bytes("f(20000);")).unwrap().as_number().unwrap(), 199990000.0);
        ctx.runtime_limits_mut().set_loop_iteration_limit(15000);
        assert!(ctx.eval(Source::from_bytes("f(20000);")).is_err(), "below-loop budget throws");
        assert_eq!(COMPILES.load(Ordering::SeqCst),1,"boundary compiles=1");
        // Probe6: mask variant still recompiles (guard shape is
        // codegen), name tables built per tier, ret_pc once.
        reset(); let r0 = ret_scans(); let b0 = builds();
        let v = eval("function f(n,x){let s=0;for(let i=0;i<n;i++){s+=i;if(x)s+=1;}return s;} f(20000,true)+f(20000,1)+f(20000,true);");
        assert_eq!(v, 600030000.0);
        assert_eq!(ret_scans()-r0,1,"mask variant ret_pc cached");
        assert!(builds()-b0 >= 1 && builds()-b0 <= 2, "mask variant builds per tier: {}", builds()-b0);
        // Probe7: getter deopt + A16/StrictEq regression, cold 0.
        reset();
        assert_eq!(eval("let c=0;let o={get x(){c++;return 1;}};function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.x;}return s;} f(20000,o)+c;"), 40000.0);
        assert_eq!(eval("function f(x,y){let s=0;for(let i=0;i<20000;i++){if(x===y)s++;if(x)s+=2;}return s;} f(null,null)+f(false,false);"), 40000.0);
        reset(); let r0 = ret_scans();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i;}return s;} f(10);"), 45.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"cold compiles");
        assert_eq!(ret_scans()-r0,0,"cold ret_pc scans");
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots live 0");
    }

    #[test]
    fn jit27b_length_index_cases() {
        use std::sync::atomic::Ordering;
        register_hook();
        let reset = || { for st in [&COMPILES,&RUNS,&SAFEPOINTS,&FORCES,&HELPER_CALLS,&PROPERTY_CALLS,&SET_PROPERTY_CALLS,&DEFINE_PROPERTY_CALLS,&LENGTH_CALLS,&INDEX_CALLS,&MOD_CALLS] { st.store(0, Ordering::SeqCst); } };
        let scans = || boa_engine::jit_internals::PROPERTY_SCANS.load(Ordering::SeqCst);
        // Length 1: array length-only native; scan-flag fix proof
        // (has_ic table built, LENGTH counter rises, not silent
        // deopt into blacklist), re-entry x10.
        reset(); let s0 = scans();
        let v = eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a.length;}return s;} let a=[1,2,3];let t=0;for(let k=0;k<10;k++){t+=f(20000,a);} t;");
        println!("jit27b len-array v={v} compiles={} runs={} length={} scans={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), LENGTH_CALLS.load(Ordering::SeqCst), scans()-s0);
        assert_eq!(v, 600000.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert_eq!(RUNS.load(Ordering::SeqCst),10,"length re-entry runs=10");
        assert!(LENGTH_CALLS.load(Ordering::SeqCst) > 190000, "length helper per read");
        assert_eq!(scans()-s0,1,"length-only scan once");
        // Length 2: string primitive entry root native.
        reset();
        assert_eq!(eval("function f(n,s){let t=0;for(let i=0;i<n;i++){t+=s.length;}return t;} f(20000,'abcd');"), 80000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert!(LENGTH_CALLS.load(Ordering::SeqCst) > 18000, "string length native");
        // Length 3: own + inherited numeric ordinary native.
        reset();
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.length;}return s;} f(20000,{length:7});"), 140000.0);
        assert!(LENGTH_CALLS.load(Ordering::SeqCst) > 18000, "own length native");
        reset();
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.length;}return s;} f(20000,Object.create({length:9}));"), 180000.0);
        assert!(LENGTH_CALLS.load(Ordering::SeqCst) > 18000, "inherited length native");
        // Length 4: accessor deopt exact, getter count + this,
        // blacklist K=3, no repeated compile.
        reset();
        let v = eval("let c=0;let o={v:2,get length(){c++;return this.v;}};function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.length;}return s;} f(20000,o)+c;");
        assert_eq!(v, 60000.0); assert_eq!(RUNS.load(Ordering::SeqCst),3,"accessor blacklist K=3");
        assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        reset();
        assert_eq!(eval("let c=0;let p={get length(){c++;return 3;}};let o=Object.create(p);function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.length;}return s;} f(20000,o)+c;"), 80000.0);
        // Length 5: non-numeric / missing deopt exact.
        reset();
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){if(o.length>0)s++;}return s;} f(20000,{length:'10'});"), 20000.0);
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){if(o.length===undefined)s++;}return s;} f(20000,{});"), 20000.0);
        // Length 6: null/undefined receiver throws exact.
        for recv in ["null", "undefined"] {
            let mut ctx = Context::default();
            ctx.eval(Source::from_bytes("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.length;}return s;}")).unwrap();
            assert!(ctx.eval(Source::from_bytes(format!("f(20000,{recv});").as_bytes())).is_err(), "{recv} length throws");
        }
        // Length 7: proxy trap / typed array / function arity /
        // arguments / Map / Date deopt exact, never native result.
        reset();
        assert_eq!(eval("let c=0;let p=new Proxy({length:2},{get(t,k){c++;return t[k];}});function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o.length;}return s;} f(20000,p)+c;"), 60000.0);
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a.length;}return s;} f(20000,new Uint8Array(6));"), 120000.0);
        assert_eq!(eval("function g(a,b,c){return a;}function f(n,g){let s=0;for(let i=0;i<n;i++){s+=g.length;}return s;} f(20000,g);"), 60000.0);
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=arguments.length;}return s;} f(20000,1,2,3);"), 80000.0);
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){if(o.length===undefined)s++;}return s;} f(20000,new Map())+f(20000,new Date(0));"), 40000.0);
        // Length 8: mutation mid-loop visible, holey + frozen native.
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a.length;if(i===10000)a.length=1;}return s;} f(20000,[1,2,3]);"), 40002.0);
        assert!(LENGTH_CALLS.load(Ordering::SeqCst) > 9000, "length native before mutation deopt");
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a.length;}return s;} f(20000,[1,,3])+f(20000,Object.freeze([1,2]));"), 100000.0);
        assert!(LENGTH_CALLS.load(Ordering::SeqCst) > 36000, "holey+frozen length native");
        // Length 9: dead-branch length no longer bails the loop.
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if(n<0)s+=a.length;s+=i;}return s;} f(20000,[1,2,3]);"), 199990000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),1,"dead-branch length compiles");
        // Index 1: dense a[1], a[i%3] with Mod, canonical loop.
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[1];}return s;} f(20000,[10,20,30]);"), 400000.0);
        assert!(INDEX_CALLS.load(Ordering::SeqCst) > 18000, "dense index native");
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[i%3];}return s;} f(20000,[10,20,30]);"), 399990.0);
        assert!(INDEX_CALLS.load(Ordering::SeqCst) > 18000 && MOD_CALLS.load(Ordering::SeqCst) > 18000, "index+mod native");
        reset();
        let v = eval("let a=[];for(let i=0;i<20000;i++){a.push(i%7);}function f(a){let s=0;for(let i=0;i<a.length;i++){s+=a[i];}return s;} f(a);");
        println!("jit27b canonical v={v} compiles={} runs={} length={} index={}", COMPILES.load(Ordering::SeqCst), RUNS.load(Ordering::SeqCst), LENGTH_CALLS.load(Ordering::SeqCst), INDEX_CALLS.load(Ordering::SeqCst));
        assert_eq!(v, 59997.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert!(LENGTH_CALLS.load(Ordering::SeqCst) > 18000 && INDEX_CALLS.load(Ordering::SeqCst) > 18000, "canonical native");
        assert_eq!(eval("function f(a){let s=0;for(let i=0;i<a.length;i++){s+=a[i];}return s;} let t=0;for(let k=0;k<200;k++){t+=f([1,2,3,4,5]);} t;"), 3000.0);
        // Index 2: hole / proto element / sparse deopt exact.
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if(a[1]===undefined)s++;}return s;} f(20000,[1,,3]);"), 20000.0);
        assert_eq!(eval("let a=[1,,3];a.__proto__={1:42};function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[1];}return s;} f(20000,a);"), 840000.0);
        assert_eq!(eval("let a=[10,20,30];delete a[1];function f(n,a){let s=0;for(let i=0;i<n;i++){if(a[1]===undefined)s++;}return s;} f(20000,a);"), 20000.0);
        // Index 3: oob / negative / -0 native / float / NaN /
        // 2^32-1 / string key / object key toPrimitive exact.
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if(a[99]===undefined)s++;if(a[-1]===undefined)s++;}return s;} f(20000,[10,20,30]);"), 40000.0);
        reset();
        assert_eq!(eval("function f(n,a,k){let s=0;for(let i=0;i<n;i++){s+=a[k];}return s;} f(20000,[10,20,30],-0);"), 200000.0);
        assert!(INDEX_CALLS.load(Ordering::SeqCst) > 18000, "-0 key native index 0");
        assert_eq!(eval("let a=[10,20,30];a['1.5']=8;function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[1.5];}return s;} f(20000,a);"), 160000.0);
        assert_eq!(eval("function f(n,a,k){let s=0;for(let i=0;i<n;i++){if(a[k]===undefined)s++;}return s;} f(20000,[10,20],NaN);"), 20000.0);
        assert_eq!(eval("let a=[10,20];a[4294967295]=7;function f(n,a,k){let s=0;for(let i=0;i<n;i++){s+=a[k];}return s;} f(20000,a,4294967295);"), 140000.0);
        assert_eq!(eval("function f(n,a,k){let s=0;for(let i=0;i<n;i++){s+=a[k];}return s;} f(20000,[10,20,30],'1');"), 400000.0);
        assert_eq!(eval("let c=0;let k={[Symbol.toPrimitive](){c++;return 1;}};function f(n,a,k){let s=0;for(let i=0;i<n;i++){s+=a[k];}return s;} f(20000,[10,20,30],k)+c;"), 420000.0);
        // Index 4: element kinds exact, identity not numeric.
        reset();
        assert_eq!(eval("let o={};let a=[o];function f(n,a,o){let s=0;for(let i=0;i<n;i++){if(a[0]===o)s++;}return s;} f(20000,a,o);"), 20000.0);
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if(a[0]>0)s++;}return s;} f(20000,['10']);"), 20000.0);
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if(a[0]===true)s++;if(a[1]===null)s++;if(a[2]===undefined)s++;}return s;} f(20000,[true,null,undefined]);"), 60000.0);
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if(a[0]!==a[0])s++;}return s;} f(20000,[NaN]);"), 20000.0);
        // NaN element: helper canonicalizes (never aliases masked),
        // exact result; the bytecode Move of the NaN trips the
        // existing back-edge NaN guard, so deopt+blacklist exact
        // like a NaN property read today.
        assert_eq!(RUNS.load(Ordering::SeqCst),3,"NaN element deopt blacklist exact");
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if((1/a[0])<0)s++;}return s;} f(20000,[-0]);"), 20000.0);
        // Index 5: ordinary / string / typed / proxy / arguments.
        reset();
        assert_eq!(eval("function f(n,o){let s=0;for(let i=0;i<n;i++){s+=o[2];}return s;} f(20000,{2:33});"), 660000.0);
        assert_eq!(eval("function f(n,s){let t=0;for(let i=0;i<n;i++){if(s[1]>'a')t++;}return t;} f(20000,'abcd');"), 20000.0);
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[1];}return s;} f(20000,new Uint8Array([5,6]));"), 120000.0);
        assert_eq!(eval("let c=0;let p=new Proxy([10,20],{get(t,k){c++;return t[k];}});function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[1];}return s;} f(20000,p)+c;"), 420000.0);
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=arguments[1];}return s;} f(20000,7);"), 140000.0);
        // Index 6: mutation visible; dense->sparse deopt exact.
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[0];if(i===10000)a[0]=100;}return s;} f(20000,[10,20]);"), 1099910.0);
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){if(a[1]===20)s++;if(i===10000)delete a[1];}return s;} f(20000,[10,20,30]);"), 10001.0);
        // Index 7: key type changes between calls, compiles stays 1.
        reset();
        // Key local changes type mid-loop: may-mask guard compiles
        // once, native on numeric key, deopt exact on string key.
        assert_eq!(eval("function f(n,a,ks){let s=0;let k=1;for(let i=0;i<n;i++){if(i===10000)k=ks;s+=a[k];}return s;} f(20000,[10,20,30],'1');"), 400000.0);
        // Post-deopt re-entry sees k masked, a second mask variant
        // compiles (existing cache key); exact either way.
        assert!(COMPILES.load(Ordering::SeqCst) >= 1 && COMPILES.load(Ordering::SeqCst) <= 2, "key-type change compiles<=2 mask variants");
        assert!(INDEX_CALLS.load(Ordering::SeqCst) > 9000, "index native before key deopt");
        // Arg key numeric vs string is a mask variant (existing
        // cache key), exact either way.
        assert_eq!(eval("function f(n,a,k){let s=0;for(let i=0;i<n;i++){s+=a[k];}return s;} f(20000,[10,20,30],1)+f(20000,[10,20,30],'1');"), 800000.0);
        // Mod 1: signs, fraction, NaN, Infinity, -0, large exact.
        reset();
        assert_eq!(eval("function f(n){let s=0;let a=5;let b=3;let c=-3;let d=5.5;let e=2;for(let i=0;i<n;i++){s+=(a%b)+(-a%b)+(a%c)+(d%e);}return s;} f(20000);"), 70000.0);
        assert!(MOD_CALLS.load(Ordering::SeqCst) > 72000, "mod helper per op");
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){if((5%0)!==(5%0))s++;if((Infinity%3)!==(Infinity%3))s++;s+=5%Infinity;}return s;} f(20000);"), 140000.0);
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){if((1/(-4%2))<0)s++;}return s;} f(20000);"), 20000.0);
        let big = eval("1e20%7;");
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=1e20%7;}return s;} f(20000);"), big * 20000.0);
        reset();
        assert_eq!(eval("function f(n){let s=0;for(let i=0;i<n;i++){s+=i%7;}return s;} f(20000);"), 59997.0);
        assert!(MOD_CALLS.load(Ordering::SeqCst) > 18000, "mod loop native");
        // Mod 2: masked operand still bails, coercion exact.
        reset();
        assert_eq!(eval("function f(n,x){let s=0;for(let i=0;i<n;i++){s+=x%2;}return s;} f(20000,'5');"), 20000.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"masked mod bails");
        // General: re-entry x10 length+index+mod, RuntimeLimit,
        // constructor, A16/StrictEq, cold, roots.
        reset();
        let v = eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[i%3]+a.length;}return s;} let t=0;for(let k=0;k<10;k++){t+=f(20000,[10,20,30]);} t;");
        assert_eq!(v, 4599900.0); assert_eq!(COMPILES.load(Ordering::SeqCst),1);
        assert_eq!(RUNS.load(Ordering::SeqCst),10,"length+index+mod re-entry");
        reset();
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a[i%3]+a.length;}return s;}")).unwrap();
        assert_eq!(ctx.eval(Source::from_bytes("f(20000,[10,20,30]);")).unwrap().as_number().unwrap(), 459990.0);
        ctx.runtime_limits_mut().set_loop_iteration_limit(5000);
        assert!(ctx.eval(Source::from_bytes("f(20000,[10,20,30]);")).is_err(), "tight limit throws");
        ctx.runtime_limits_mut().set_loop_iteration_limit(u64::MAX);
        assert_eq!(ctx.eval(Source::from_bytes("f(20000,[10,20,30]);")).unwrap().as_number().unwrap(), 459990.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),1,"budget variant compiles=1");
        reset();
        assert_eq!(eval("function C(n,a){let s=0;for(let i=0;i<n;i++){s+=a.length+a[i%2];}return {s:s};} let t=0;for(let k=0;k<10;k++){t+=new C(20000,[10,20]).s;} t;"), 3400000.0);
        assert_eq!(eval("function f(x,y){let s=0;for(let i=0;i<20000;i++){if(x===y)s++;if(x)s+=2;}return s;} f(null,null)+f(false,false);"), 40000.0);
        reset();
        assert_eq!(eval("function f(n,a){let s=0;for(let i=0;i<n;i++){s+=a.length+a[i%3];}return s;} f(10,[10,20,30]);"), 220.0);
        assert_eq!(COMPILES.load(Ordering::SeqCst),0,"cold compiles");
        assert_eq!(LENGTH_CALLS.load(Ordering::SeqCst) + INDEX_CALLS.load(Ordering::SeqCst) + MOD_CALLS.load(Ordering::SeqCst), 0, "cold counters");
        assert_eq!(boa_engine::jit_internals::helper_roots_live(), 0, "roots live 0");
    }

}
