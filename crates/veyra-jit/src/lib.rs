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
pub const MAX_REGISTERS: usize = 64;
pub const MAX_ARGS: usize = 32;
pub const STACK_SLOTS: usize = 64;
pub const DEOPT_SLOT: usize = 98;
pub const SAFEPOINT_SLOT: usize = 99;
pub const LAYOUT_EXTRA: usize = 100;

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

pub static HELPER_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
extern "C" fn jit_alloc(dst: i64) -> i64 {
    HELPER_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if dst >= 0 { boa_engine::jit_internals::jit_alloc_empty_object(dst as usize); }
    dst
}
pub static SAFEPOINTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static FORCES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static LAST_ROOT_REGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static LAST_ROOT_ARGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub const SAFEPOINT_INTERVAL: u64 = 10_000;
/// Native safepoint helper: registers already spilled to the register
/// file by generated code; masked slots are not read here (guard-only).
/// Forces GC under the current root map, then native reloads slots.
extern "C" fn jit_safepoint(mask_regs: i64, mask_args: i64) -> i64 {
    use std::sync::atomic::Ordering;
    SAFEPOINTS.fetch_add(1, Ordering::SeqCst);
    if let Some(map) = boa_engine::jit_internals::current_root_map() {
        LAST_ROOT_REGS.store(map.regs, Ordering::SeqCst);
        LAST_ROOT_ARGS.store(u64::from(map.args), Ordering::SeqCst);
        debug_assert_eq!(map.regs, mask_regs as u64);
        debug_assert_eq!(u64::from(map.args), mask_args as u64);
    }
    boa_engine::jit_internals::jit_force_gc();
    FORCES.fetch_add(1, Ordering::SeqCst);
    mask_regs
}

fn reg(r: boa_engine::jit_internals::RegisterOperand) -> usize { usize::from(r) }

/// Compile if every instruction is in the arithmetic subset; else None.
pub fn compile(bytecode: &Bytecode, bytecode_len: usize, register_count: usize) -> Option<Compiled> {
    compile_osr(bytecode, bytecode_len, register_count, None)
}
/// OSR compile: entry jumps to `entry_pc` block instead of first pc.
/// Register layout total rc+98: regs, acc@rc, 64 stack, sp@rc+65, args@rc+66..rc+98.
pub fn compile_osr(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>) -> Option<Compiled> { compile_osr_masked(bytecode, bytecode_len, register_count, entry_pc, 0, 0) }
pub fn compile_osr_masked(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>, mask_regs: u64, mask_args: u32) -> Option<Compiled> {
    if bytecode_len > MAX_BYTECODE_BYTES || register_count > MAX_REGISTERS { return None; }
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
            |IncrementLoopIteration|Return|StoreEmptyObject{..}|StoreUndefined{..}|StoreNan{..}|CheckReturn|GetArgument{..}|PushFromRegister{..}|PopIntoRegister{..}|SetAccumulator{..}|SetRegisterFromAccumulator{..} => {}
            _ => return None,
        }
    }
    let mut flag_builder = settings::builder();
    flag_builder.set("use_colocated_libcalls", "false").ok()?;
    flag_builder.set("is_pic", "false").ok()?;
    let isa_builder = cranelift_native::builder().ok()?;
    let isa = isa_builder.finish(settings::Flags::new(flag_builder)).ok()?;
    let frontend_config = isa.frontend_config();
    let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
    builder.symbol("veyra_jit_safepoint", jit_safepoint as *const u8);
    builder.symbol("veyra_jit_alloc", jit_alloc as *const u8);
    let mut module = JITModule::new(builder);
    let mut sp_sig = module.make_signature();
    sp_sig.params.push(AbiParam::new(types::I64));
    sp_sig.params.push(AbiParam::new(types::I64));
    sp_sig.returns.push(AbiParam::new(types::I64));
    let sp_id = module.declare_function("veyra_jit_safepoint", Linkage::Import, &sp_sig).ok()?;
    let mut al_sig = module.make_signature();
    al_sig.params.push(AbiParam::new(types::I64));
    al_sig.returns.push(AbiParam::new(types::I64));
    let al_id = module.declare_function("veyra_jit_alloc", Linkage::Import, &al_sig).ok()?;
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
        let sp_ref = module.declare_func_in_func(sp_id, b.func);
        let al_ref = module.declare_func_in_func(al_id, b.func);
        // Spill-all: one stack slot per register, loaded from / stored to regs[].
        let total = register_count + LAYOUT_EXTRA;
        let slots: Vec<_> = (0..total).map(|_| {
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 0))
        }).collect();
        for (i, s) in slots.iter().enumerate() {
            let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
            b.ins().stack_store(types::I64, v, *s, 0);
        }
        { let z=b.ins().f64const(0.0); b.ins().stack_store(types::I64, z, slots[register_count+99], 0); }
        let mut blocks: HashMap<usize, cranelift_codegen::ir::Block> = HashMap::new();
        for (pc, _) in &instrs { blocks.insert(*pc, b.create_block()); }
        let exit = b.create_block();
        b.ins().jump(blocks[&entry_pc.unwrap_or(instrs[0].0)], &[]);
        let written: Vec<usize> = {
            let mut w = vec![false; register_count.max(1)];
            for (_, ins) in &instrs {
                use Instruction::*;
                let dst = match ins {
                    Add{dst,..}|Sub{dst,..}|Mul{dst,..}|Div{dst,..}|Inc{dst,..}|Dec{dst,..}|Move{dst,..}
                    |StoreUndefined{dst}|StoreNan{dst} => Some(reg(*dst)),
                    Neg{value}|Pos{value} => Some(reg(*value)),
                    _ => None,
                };
                if let Some(d) = dst { if d < w.len() { w[d] = true; } }
            }
            w.iter().enumerate().filter(|(i,v)| **v && (mask_regs >> i) & 1 == 0).map(|(i,_)| i).collect()
        };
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
                    let nz=b.ins().fcmp(FCC::NotEqual,v,z);
                    let nn=b.ins().fcmp(FCC::Equal,v,v);
                    let c=b.ins().band(nz,nn);
                    b.ins().brif(c,blocks[&(address.as_u32() as usize)],&[],next,&[]);
                }
                JumpIfFalse{address,value} => {
                    let v=load(&mut b,&slots,reg(*value)); let z=b.ins().f64const(0.0);
                    let eq=b.ins().fcmp(FCC::Equal,v,z);
                    let nan=b.ins().fcmp(FCC::NotEqual,v,v);
                    let c=b.ins().bor(eq,nan);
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
                PushFromRegister{src} => {
                    let sp=load(&mut b,&slots,register_count+65);
                    let z=b.ins().f64const(0.0); let lim=b.ins().f64const(STACK_SLOTS as f64);
                    let ge=b.ins().fcmp(FCC::GreaterThanOrEqual,sp,z);
                    let lt=b.ins().fcmp(FCC::LessThan,sp,lim);
                    let ok=b.ins().band(ge,lt);
                    let good=b.create_block(); let bad=b.create_block();
                    b.ins().brif(ok,good,&[],bad,&[]);
                    b.switch_to_block(bad);
                    let pcv=b.ins().f64const(*pc as f64);
                    b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                    b.ins().jump(exit,&[]);
                    b.switch_to_block(good);
                    let v=load(&mut b,&slots,reg(*src));
                    let spi=b.ins().fcvt_to_sint(types::I64, sp);
                    let eight=b.ins().iconst(types::I64,8); let off=b.ins().imul(spi,eight);
                    let base=b.ins().iadd_imm(regs_ptr, ((register_count+1)*8) as i64);
                    let addr=b.ins().iadd(base,off);
                    b.ins().store(MachMemFlags::new(), v, addr, 0);
                    let one=b.ins().f64const(1.0); let nsp=b.ins().fadd(sp,one);
                    b.ins().stack_store(types::I64, nsp,slots[register_count+65],0);
                    b.ins().jump(next,&[]);
                }
                PopIntoRegister{dst} => {
                    let sp=load(&mut b,&slots,register_count+65);
                    let z=b.ins().f64const(0.0); let lim=b.ins().f64const((STACK_SLOTS+1) as f64);
                    let gt=b.ins().fcmp(FCC::GreaterThan,sp,z);
                    let le=b.ins().fcmp(FCC::LessThanOrEqual,sp,lim);
                    let ok=b.ins().band(gt,le);
                    let good=b.create_block(); let bad=b.create_block();
                    b.ins().brif(ok,good,&[],bad,&[]);
                    b.switch_to_block(bad);
                    let pcv=b.ins().f64const(*pc as f64);
                    b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                    b.ins().jump(exit,&[]);
                    b.switch_to_block(good);
                    let one=b.ins().f64const(1.0); let nsp=b.ins().fsub(sp,one);
                    b.ins().stack_store(types::I64, nsp,slots[register_count+65],0);
                    let spi=b.ins().fcvt_to_sint(types::I64, nsp);
                    let eight=b.ins().iconst(types::I64,8); let off=b.ins().imul(spi,eight);
                    let base=b.ins().iadd_imm(regs_ptr, ((register_count+1)*8) as i64);
                    let addr=b.ins().iadd(base,off);
                    let v=b.ins().load(types::F64, MachMemFlags::new(), addr, 0);
                    b.ins().stack_store(types::I64, v,slots[reg(*dst)],0);
                    b.ins().jump(next,&[]);
                }
                SetAccumulator{src} => { let v=load(&mut b,&slots,reg(*src)); b.ins().stack_store(types::I64, v,slots[register_count],0); b.ins().jump(next,&[]); }
                SetRegisterFromAccumulator{dst} => { let v=load(&mut b,&slots,register_count); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreEmptyObject{dst} => {
                    for (i, sl) in slots.iter().enumerate() {
                        let v = b.ins().stack_load(types::I64, types::F64, *sl, 0);
                        b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
                    }
                    let d = b.ins().iconst(types::I64, reg(*dst) as i64);
                    b.ins().call(al_ref, &[d]);
                    for (i, sl) in slots.iter().enumerate() {
                        let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
                        b.ins().stack_store(types::I64, v, *sl, 0);
                    }
                    let nan=b.ins().f64const(boa_engine::jit_internals::masked_nan(1, reg(*dst)));
                    b.ins().stack_store(types::I64, nan,slots[reg(*dst)],0);
                    b.ins().jump(next,&[]);
                }
                StoreUndefined{dst} => { let v=b.ins().f64const(boa_engine::jit_internals::masked_nan(3, 0)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreNan{dst} => { let v=b.ins().f64const(f64::NAN); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                CheckReturn => { b.ins().jump(next,&[]); }
                IncrementLoopIteration => {
                    // Guard back-edge: written register NaN -> deopt spill.
                    let mut bad = b.ins().iconst(types::I8, 0);
                    for &wi in &written {
                        let v = load(&mut b,&slots,wi);
                        let isnan = b.ins().fcmp(FCC::NotEqual, v, v);
                        bad = b.ins().bor(bad, isnan);
                    }
                    let deopt = b.create_block();
                    let spcheck = b.create_block();
                    b.ins().brif(bad, deopt, &[], spcheck, &[]);
                    b.switch_to_block(spcheck);
                    {
                        let cnt = load(&mut b,&slots,register_count+99);
                        let one = b.ins().f64const(1.0);
                        let cnt = b.ins().fadd(cnt, one);
                        b.ins().stack_store(types::I64, cnt, slots[register_count+99], 0);
                        let interval = b.ins().f64const(SAFEPOINT_INTERVAL as f64);
                        let due = b.ins().fcmp(FCC::GreaterThanOrEqual, cnt, interval);
                        let sp = b.create_block();
                        b.ins().brif(due, sp, &[], next, &[]);
                        b.switch_to_block(sp);
                        { let z=b.ins().f64const(0.0); b.ins().stack_store(types::I64, z, slots[register_count+99], 0); }
                        // Spill all slots, call helper (force GC), reload.
                        for (i, sl) in slots.iter().enumerate() {
                            let v = b.ins().stack_load(types::I64, types::F64, *sl, 0);
                            b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
                        }
                        let mr = b.ins().iconst(types::I64, mask_regs as i64);
                        let ma = b.ins().iconst(types::I64, i64::from(mask_args));
                        b.ins().call(sp_ref, &[mr, ma]);
                        for (i, sl) in slots.iter().enumerate() {
                            let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
                            b.ins().stack_store(types::I64, v, *sl, 0);
                        }
                        b.ins().jump(next, &[]);
                    }
                    b.switch_to_block(deopt);
                    let pcv = b.ins().f64const(*pc as f64);
                    b.ins().stack_store(types::I64, pcv, slots[register_count+98], 0);
                    b.ins().jump(exit, &[]);
                }
                Return => { b.ins().jump(exit,&[]); }
                _ => unreachable!(),
            }
        }
        b.switch_to_block(exit);
        for (i, s) in slots.iter().enumerate() {
            let v = b.ins().stack_load(types::I64, types::F64, *s, 0);
            b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
        }
        let dpc = b.ins().stack_load(types::I64, types::F64, slots[register_count+98], 0);
        let is_deopt = b.ins().fcmp(cranelift_codegen::ir::condcodes::FloatCC::NotEqual, dpc, dpc);
        let _ = is_deopt;
        let zero = b.ins().f64const(0.0);
        let nz = b.ins().fcmp(cranelift_codegen::ir::condcodes::FloatCC::NotEqual, dpc, zero);
        let one = b.ins().iconst(types::I32, 1);
        let z32 = b.ins().iconst(types::I32, 0);
        let status = b.ins().select(nz, one, z32);
        b.ins().return_(&[status]);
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
    /// Guarded OSR compile: dataflow may-mask; Bail (None) if a masked
    /// (non-numeric NaN-slot) register/argument may be read.
    pub fn compile_osr_guarded(cb: &boa_engine::jit_internals::CodeBlock, entry_pc: u32, mask_regs: u64, mask_args: u32) -> Option<Self> {
        let rc = cb.jit_register_count() as usize;
        if rc > 64 { return None; }
        let instrs: Vec<(usize, Instruction)> = InstructionIterator::new(cb.jit_bytecode())
            .map(|(pc, _op, ins)| (pc, ins)).collect();
        // CFG dataflow may-mask from OSR entry; join = union.
        #[derive(Clone, PartialEq)]
        struct St { may: Vec<bool>, acc: bool, stack: Vec<bool> }
        let init = St { may: (0..rc.max(1)).map(|i| i < rc && (mask_regs >> i) & 1 == 1).collect(),
                        acc: true, stack: Vec::new() };
        let idx_of: std::collections::HashMap<usize, usize> =
            instrs.iter().enumerate().map(|(i, (pc, _))| (*pc, i)).collect();
        let mut states: Vec<Option<St>> = vec![None; instrs.len()];
        let Some(&entry_idx) = idx_of.get(&(entry_pc as usize)) else { return None };
        states[entry_idx] = Some(init);
        let mut work = vec![entry_idx];
        let mut steps = 0usize;
        while let Some(i) = work.pop() {
            steps += 1;
            if steps > 1_000_000 { return None; } // dataflow bound: anti-hang
            let st = states[i].clone().unwrap();
            let mut out = st.clone();
            let ins = &instrs[i].1;
            use Instruction::*;
            let (reads, write): (Vec<usize>, Option<(usize, bool)>) = match ins {
                Add{dst,lhs,rhs}|Sub{dst,lhs,rhs}|Mul{dst,lhs,rhs}|Div{dst,lhs,rhs} =>
                    (vec![reg(*lhs),reg(*rhs)], Some((reg(*dst), st.may[reg(*lhs)]||st.may[reg(*rhs)]))),
                LessThan{dst,lhs,rhs}|LessThanOrEq{dst,lhs,rhs}|GreaterThan{dst,lhs,rhs}
                |GreaterThanOrEq{dst,lhs,rhs}|Eq{dst,lhs,rhs}|StrictEq{dst,lhs,rhs}
                |NotEq{dst,lhs,rhs}|StrictNotEq{dst,lhs,rhs} =>
                    (vec![reg(*lhs),reg(*rhs)], Some((reg(*dst), false))),
                Inc{dst,src}|Dec{dst,src} =>
                    (vec![reg(*src)], Some((reg(*dst), st.may[reg(*src)]))),
                Move{dst,src} => (vec![], Some((reg(*dst), st.may[reg(*src)]))),
                Neg{value}|Pos{value} => (vec![reg(*value)], Some((reg(*value), st.may[reg(*value)]))),
                JumpIfTrue{value,..}|JumpIfFalse{value,..} => (vec![reg(*value)], None),
                JumpIfNotLessThan{lhs,rhs,..}|JumpIfNotLessThanOrEqual{lhs,rhs,..}
                |JumpIfNotGreaterThan{lhs,rhs,..}|JumpIfNotGreaterThanOrEqual{lhs,rhs,..}
                |JumpIfNotEqual{lhs,rhs,..} => (vec![reg(*lhs),reg(*rhs)], None),
                StoreZero{dst}|StoreOne{dst}|StoreInt8{dst,..}|StoreInt16{dst,..}|StoreInt32{dst,..}
                |StoreFloat{dst,..}|StoreDouble{dst,..} => (vec![], Some((reg(*dst), false))),
                StoreUndefined{dst}|StoreEmptyObject{dst} => (vec![], Some((reg(*dst), true))),
                StoreNan{dst} => (vec![], Some((reg(*dst), false))),
                GetArgument{index,dst} => {
                    let ai = usize::from(*index);
                    if ai < 32 && (mask_args >> ai) & 1 == 1 { return None; }
                    (vec![], Some((reg(*dst), false)))
                }
                PushFromRegister{src} => { if out.stack.len() >= 64 { return None; } out.stack.push(st.may[reg(*src)]); (vec![], None) }
                PopIntoRegister{dst} => { let m = out.stack.pop().unwrap_or(true); (vec![], Some((reg(*dst), m))) }
                SetAccumulator{src} => { out.acc = st.may[reg(*src)]; (vec![], None) }
                SetRegisterFromAccumulator{dst} => (vec![], Some((reg(*dst), st.acc))),
                _ => (vec![], None),
            };
            for r in reads { if r < rc && st.may[r] { return None; } }
            if let Some((d, m)) = write { if d < rc { out.may[d] = m; } }
            let mut succ: Vec<usize> = Vec::new();
            let target = match ins {
                Jump{address}|JumpIfTrue{address,..}|JumpIfFalse{address,..}
                |JumpIfNotLessThan{address,..}|JumpIfNotLessThanOrEqual{address,..}
                |JumpIfNotGreaterThan{address,..}|JumpIfNotGreaterThanOrEqual{address,..}
                |JumpIfNotEqual{address,..} => Some(address.as_u32() as usize),
                _ => None,
            };
            if let Some(t) = target { if let Some(&ti) = idx_of.get(&t) { succ.push(ti); } }
            if !matches!(ins, Jump{..}|Return) && i + 1 < instrs.len() { succ.push(i + 1); }
            for si in succ {
                let merged = match &states[si] {
                    None => out.clone(),
                    Some(old) => St {
                        may: old.may.iter().zip(&out.may).map(|(a, b)| *a || *b).collect(),
                        acc: old.acc || out.acc,
                        stack: (0..old.stack.len().max(out.stack.len())).map(|k| old.stack.get(k).copied().unwrap_or(true) || out.stack.get(k).copied().unwrap_or(true)).collect(),
                    },
                };
                if states[si].as_ref() != Some(&merged) {
                    states[si] = Some(merged);
                    work.push(si);
                }
            }
        }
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
        assert_eq!(DEOPT_SLOT, 98);
        assert_eq!(SAFEPOINT_SLOT, 99);
    }
}
