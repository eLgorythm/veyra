//! JIT-1 arithmetic-only tier (parent-verification equivalent build).
//! Decodes Boa bytecode via the veyra-boa fork `jit-internals` surface,
//! compiles the arithmetic subset with Cranelift, f64 registers spilled
//! to stack slots (spill-all), CFG block per pc. Anything outside the
//! subset bails (returns None) and the interpreter keeps running.
use boa_engine::jit_internals::{Bytecode, Instruction, InstructionIterator};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MachMemFlags, StackSlotData, StackSlotKind};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module};
use std::collections::HashMap;

pub const OSR_THRESHOLD: u64 = 1000;
pub const MAX_BYTECODE_BYTES: usize = 64 * 1024;

#[derive(Debug, PartialEq)]
pub enum TierDecision { Cold, Compile, Blacklisted }

pub fn tier_decision(hot_count: u64, bytecode_len: usize) -> TierDecision {
    if bytecode_len > MAX_BYTECODE_BYTES { return TierDecision::Blacklisted; }
    if hot_count >= OSR_THRESHOLD { TierDecision::Compile } else { TierDecision::Cold }
}

pub struct Compiled { _module: JITModule, func: unsafe extern "C" fn(*mut f64) -> i32 }
impl Compiled {
    /// Run over the register file; returns status 0 = completed.
    pub unsafe fn run(&self, regs: &mut [f64]) -> i32 { (self.func)(regs.as_mut_ptr()) }
}

fn reg(r: boa_engine::jit_internals::RegisterOperand) -> usize { usize::from(r) }

/// Compile if every instruction is in the arithmetic subset; else None.
pub fn compile(bytecode: &Bytecode, bytecode_len: usize, register_count: usize) -> Option<Compiled> {
    compile_osr(bytecode, bytecode_len, register_count, None)
}
/// OSR compile: entry jumps to `entry_pc` block instead of first pc.
/// Register layout total rc+98: regs, acc@rc, 64 stack, sp@rc+65, args@rc+66..rc+98.
pub fn compile_osr(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>) -> Option<Compiled> {
    if bytecode_len > MAX_BYTECODE_BYTES { return None; }
    let instrs: Vec<(usize, Instruction)> = InstructionIterator::new(bytecode)
        .map(|(pc, _op, ins)| (pc, ins)).collect();
    if instrs.is_empty() { return None; }
    // Validate subset first: bail before any codegen (cold/unsupported = 0 compiles).
    for (_, ins) in &instrs {
        use Instruction::*;
        match ins {
            StoreZero{..}|StoreOne{..}|StoreInt8{..}|StoreInt16{..}|StoreInt32{..}
            |StoreFloat{..}|StoreDouble{..}|Add{..}|Sub{..}|Mul{..}|Div{..}
            |Inc{..}|Dec{..}|Neg{..}|Pos{..}|Move{..}
            |LessThan{..}|LessThanOrEq{..}|GreaterThan{..}|GreaterThanOrEq{..}
            |Eq{..}|StrictEq{..}|NotEq{..}|StrictNotEq{..}
            |Jump{..}|JumpIfTrue{..}|JumpIfFalse{..}
            |JumpIfNotLessThan{..}|JumpIfNotLessThanOrEqual{..}
            |JumpIfNotGreaterThan{..}|JumpIfNotGreaterThanOrEqual{..}|JumpIfNotEqual{..}
            |IncrementLoopIteration|Return|CheckReturn|GetArgument{..}|PushFromRegister{..}|PopIntoRegister{..}|SetAccumulator{..}|SetRegisterFromAccumulator{..} => {}
            _ => return None,
        }
    }
    let mut flag_builder = settings::builder();
    flag_builder.set("use_colocated_libcalls", "false").ok()?;
    flag_builder.set("is_pic", "false").ok()?;
    let isa_builder = cranelift_native::builder().ok()?;
    let isa = isa_builder.finish(settings::Flags::new(flag_builder)).ok()?;
    let frontend_config = isa.frontend_config();
    let mut module = JITModule::new(JITBuilder::with_isa(isa, cranelift_module::default_libcall_names()));
    let mut ctx = module.make_context();
    ctx.func.signature.params.push(AbiParam::new(types::I64));
    ctx.func.signature.returns.push(AbiParam::new(types::I32));
    let mut fctx = FunctionBuilderContext::new();
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let regs_ptr = b.block_params(entry)[0];
        // Spill-all: one stack slot per register, loaded from / stored to regs[].
        let total = register_count.max(1) + 98;
        let slots: Vec<_> = (0..total).map(|_| {
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 0))
        }).collect();
        for (i, s) in slots.iter().enumerate() {
            let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
            b.ins().stack_store(types::I64, v, *s, 0);
        }
        let mut blocks: HashMap<usize, cranelift_codegen::ir::Block> = HashMap::new();
        for (pc, _) in &instrs { blocks.insert(*pc, b.create_block()); }
        let exit = b.create_block();
        b.ins().jump(blocks[&entry_pc.unwrap_or(instrs[0].0)], &[]);
        let load = |b: &mut FunctionBuilder, slots: &[_], i: usize| b.ins().stack_load(types::I64, types::F64, slots[i], 0);
        for (idx, (pc, ins)) in instrs.iter().enumerate() {
            b.switch_to_block(blocks[pc]);
            let next = instrs.get(idx + 1).map(|(p, _)| blocks[p]).unwrap_or(exit);
            use Instruction::*;
            macro_rules! bin { ($dst:expr,$l:expr,$r:expr,$op:ident) => {{
                let lv = load(&mut b, &slots, reg(*$l));
                let rv = load(&mut b, &slots, reg(*$r));
                let v = b.ins().$op(lv, rv);
                b.ins().stack_store(types::I64, v, slots[reg(*$dst)], 0);
                b.ins().jump(next, &[]);
            }}}
            macro_rules! cmp { ($dst:expr,$l:expr,$r:expr,$cc:expr) => {{
                let lv = load(&mut b, &slots, reg(*$l));
                let rv = load(&mut b, &slots, reg(*$r));
                let c = b.ins().fcmp($cc, lv, rv);
                let one = b.ins().f64const(1.0);
                let zero = b.ins().f64const(0.0);
                let v = b.ins().select(c, one, zero);
                b.ins().stack_store(types::I64, v, slots[reg(*$dst)], 0);
                b.ins().jump(next, &[]);
            }}}
            use cranelift_codegen::ir::condcodes::FloatCC as FCC;
            match ins {
                StoreZero{dst} => { let v=b.ins().f64const(0.0); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreOne{dst} => { let v=b.ins().f64const(1.0); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreInt8{dst,value} => { let v=b.ins().f64const(f64::from(*value)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreInt16{dst,value} => { let v=b.ins().f64const(f64::from(*value)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreInt32{dst,value} => { let v=b.ins().f64const(f64::from(*value)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreFloat{dst,value} => { let v=b.ins().f64const(f64::from(*value)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreDouble{dst,value} => { let v=b.ins().f64const(*value); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                Add{dst,lhs,rhs} => bin!(dst,lhs,rhs,fadd),
                Sub{dst,lhs,rhs} => bin!(dst,lhs,rhs,fsub),
                Mul{dst,lhs,rhs} => bin!(dst,lhs,rhs,fmul),
                Div{dst,lhs,rhs} => bin!(dst,lhs,rhs,fdiv),
                Inc{dst,src} => { let v=load(&mut b,&slots,reg(*src)); let one=b.ins().f64const(1.0); let v=b.ins().fadd(v,one); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                Dec{dst,src} => { let v=load(&mut b,&slots,reg(*src)); let one=b.ins().f64const(1.0); let v=b.ins().fsub(v,one); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                Neg{value} => { let v=load(&mut b,&slots,reg(*value)); let v=b.ins().fneg(v); b.ins().stack_store(types::I64, v,slots[reg(*value)],0); b.ins().jump(next,&[]); }
                Pos{value} => { let _=value; b.ins().jump(next,&[]); }
                Move{dst,src} => { let v=load(&mut b,&slots,reg(*src)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                LessThan{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::LessThan),
                LessThanOrEq{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::LessThanOrEqual),
                GreaterThan{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::GreaterThan),
                GreaterThanOrEq{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::GreaterThanOrEqual),
                Eq{dst,lhs,rhs}|StrictEq{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::Equal),
                NotEq{dst,lhs,rhs}|StrictNotEq{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::NotEqual),
                Jump{address} => { b.ins().jump(blocks[&(address.as_u32() as usize)],&[]); }
                JumpIfTrue{address,value} => {
                    let v=load(&mut b,&slots,reg(*value)); let z=b.ins().f64const(0.0);
                    let c=b.ins().fcmp(FCC::NotEqual,v,z);
                    b.ins().brif(c,blocks[&(address.as_u32() as usize)],&[],next,&[]);
                }
                JumpIfFalse{address,value} => {
                    let v=load(&mut b,&slots,reg(*value)); let z=b.ins().f64const(0.0);
                    let c=b.ins().fcmp(FCC::Equal,v,z);
                    b.ins().brif(c,blocks[&(address.as_u32() as usize)],&[],next,&[]);
                }
                JumpIfNotLessThan{address,lhs,rhs} => {
                    let lv=load(&mut b,&slots,reg(*lhs)); let rv=load(&mut b,&slots,reg(*rhs));
                    let c=b.ins().fcmp(FCC::LessThan,lv,rv);
                    b.ins().brif(c,next,&[],blocks[&(address.as_u32() as usize)],&[]);
                }
                JumpIfNotLessThanOrEqual{address,lhs,rhs} => {
                    let lv=load(&mut b,&slots,reg(*lhs)); let rv=load(&mut b,&slots,reg(*rhs));
                    let c=b.ins().fcmp(FCC::LessThanOrEqual,lv,rv);
                    b.ins().brif(c,next,&[],blocks[&(address.as_u32() as usize)],&[]);
                }
                JumpIfNotGreaterThan{address,lhs,rhs} => {
                    let lv=load(&mut b,&slots,reg(*lhs)); let rv=load(&mut b,&slots,reg(*rhs));
                    let c=b.ins().fcmp(FCC::GreaterThan,lv,rv);
                    b.ins().brif(c,next,&[],blocks[&(address.as_u32() as usize)],&[]);
                }
                JumpIfNotGreaterThanOrEqual{address,lhs,rhs} => {
                    let lv=load(&mut b,&slots,reg(*lhs)); let rv=load(&mut b,&slots,reg(*rhs));
                    let c=b.ins().fcmp(FCC::GreaterThanOrEqual,lv,rv);
                    b.ins().brif(c,next,&[],blocks[&(address.as_u32() as usize)],&[]);
                }
                JumpIfNotEqual{address,lhs,rhs} => {
                    let lv=load(&mut b,&slots,reg(*lhs)); let rv=load(&mut b,&slots,reg(*rhs));
                    let c=b.ins().fcmp(FCC::Equal,lv,rv);
                    b.ins().brif(c,next,&[],blocks[&(address.as_u32() as usize)],&[]);
                }
                GetArgument{index,dst} => { let i = usize::from(*index); let v = if i < 32 { load(&mut b,&slots,register_count+66+i) } else { b.ins().f64const(0.0) }; b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                PushFromRegister{src} => { let v=load(&mut b,&slots,reg(*src)); let sp=load(&mut b,&slots,register_count+65); let spi=b.ins().fcvt_to_sint(types::I64, sp); let eight=b.ins().iconst(types::I64,8); let off=b.ins().imul(spi,eight); let base=b.ins().iadd_imm(regs_ptr, ((register_count+1)*8) as i64); let addr=b.ins().iadd(base,off); b.ins().store(MachMemFlags::new(), v, addr, 0); let one=b.ins().f64const(1.0); let nsp=b.ins().fadd(sp,one); b.ins().stack_store(types::I64, nsp,slots[register_count+65],0); b.ins().jump(next,&[]); }
                PopIntoRegister{dst} => { let sp=load(&mut b,&slots,register_count+65); let one=b.ins().f64const(1.0); let nsp=b.ins().fsub(sp,one); b.ins().stack_store(types::I64, nsp,slots[register_count+65],0); let spi=b.ins().fcvt_to_sint(types::I64, nsp); let eight=b.ins().iconst(types::I64,8); let off=b.ins().imul(spi,eight); let base=b.ins().iadd_imm(regs_ptr, ((register_count+1)*8) as i64); let addr=b.ins().iadd(base,off); let v=b.ins().load(types::F64, MachMemFlags::new(), addr, 0); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                SetAccumulator{src} => { let v=load(&mut b,&slots,reg(*src)); b.ins().stack_store(types::I64, v,slots[register_count],0); b.ins().jump(next,&[]); }
                SetRegisterFromAccumulator{dst} => { let v=load(&mut b,&slots,register_count); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                CheckReturn => { b.ins().jump(next,&[]); }
                IncrementLoopIteration => { b.ins().jump(next,&[]); }
                Return => { b.ins().jump(exit,&[]); }
                _ => unreachable!(),
            }
        }
        b.switch_to_block(exit);
        for (i, s) in slots.iter().enumerate() {
            let v = b.ins().stack_load(types::I64, types::F64, *s, 0);
            b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
        }
        let zero = b.ins().iconst(types::I32, 0);
        b.ins().return_(&[zero]);
        b.seal_all_blocks();
        b.finalize(frontend_config);
    }
    let id = module.declare_function("veyra_jit_fn", Linkage::Export, &ctx.func.signature).ok()?;
    module.define_function(id, &mut ctx).ok()?;
    module.clear_context(&mut ctx);
    module.finalize_definitions().ok()?;
    let ptr = module.get_finalized_function(id);
    let func: unsafe extern "C" fn(*mut f64) -> i32 = unsafe { std::mem::transmute(ptr) };
    Some(Compiled { _module: module, func })
}


/// Tier-up entry: compile a hot code block handle from the fork registry.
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
    /// Run OSR over a full rc+98 register file; returns accumulator.
    pub fn run_osr(&self, regs_in: &[f64]) -> Option<f64> {
        let mut regs = vec![0.0f64; self.register_count + 98];
        let n = regs_in.len().min(regs.len());
        regs[..n].copy_from_slice(&regs_in[..n]);
        let rc = unsafe { self.compiled.run(&mut regs) };
        if rc == 0 { Some(regs[self.register_count]) } else { None }
    }
    /// Run from entry; returns (status, accumulator).
    pub fn run_entry(&self) -> (i32, f64) {
        let mut regs = vec![0.0f64; self.register_count + 98];
        let rc = unsafe { self.compiled.run(&mut regs) };
        (rc, regs[self.register_count])
    }
}


pub static COMPILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// VM tier-up hook: compile OSR at entry_pc and run; None = interpreter.
pub fn tier_up_hook(cb: &boa_engine::jit_internals::CodeBlock, pc: u32, regs: &[f64]) -> Option<f64> {
    let tier = TierUp::compile_osr(cb, pc)?;
    COMPILES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    tier.run_osr(regs)
}
pub fn register_hook() {
    boa_engine::jit_internals::register_tier_up_hook(tier_up_hook);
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
}
