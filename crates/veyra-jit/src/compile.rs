use boa_engine::jit_internals::{Bytecode, Instruction, InstructionIterator};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MachMemFlags, StackSlotData, StackSlotKind};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module};
use std::collections::HashMap;
use crate::gc::{jit_safepoint, SAFEPOINT_INTERVAL};
use crate::helper::jit_alloc;
use crate::guard::validate_instruction_bounds;
use crate::{register_file_len, DEOPT_SLOT, MAX_ARGS, MAX_BYTECODE_BYTES, MAX_REGISTERS, SAFEPOINT_SLOT, STACK_SLOTS};

pub struct Compiled { _module: JITModule, func: unsafe extern "C" fn(*mut f64) -> i32, register_count: usize }
impl Compiled {
    /// Run over the register file; returns status 0 = completed.
    /// Panics if the buffer is shorter than register_file_len(rc):
    /// native code touches deopt/safepoint slots at rc+98/rc+99.
    pub unsafe fn run(&self, regs: &mut [f64]) -> i32 {
        assert!(regs.len() >= register_file_len(self.register_count),
            "register file too short: {} < {}", regs.len(), register_file_len(self.register_count));
        (self.func)(regs.as_mut_ptr())
    }
}


pub(crate) fn reg(r: boa_engine::jit_internals::RegisterOperand) -> usize { usize::from(r) }

/// Compile if every instruction is in the arithmetic subset; else None.
pub fn compile(bytecode: &Bytecode, bytecode_len: usize, register_count: usize) -> Option<Compiled> {
    compile_osr(bytecode, bytecode_len, register_count, None)
}
/// OSR compile: entry jumps to `entry_pc` block instead of first pc.
/// Register layout total register_file_len(rc)=rc+100: regs, acc@rc,
/// 64 stack, sp@rc+65, args@rc+66..rc+98, deopt@rc+98, safepoint@rc+99.
pub fn compile_osr(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>) -> Option<Compiled> { compile_osr_masked(bytecode, bytecode_len, register_count, entry_pc, 0, 0) }
pub fn compile_osr_masked(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>, mask_regs: u64, mask_args: u32) -> Option<Compiled> {
    if bytecode_len > MAX_BYTECODE_BYTES || register_count > MAX_REGISTERS { return None; }
    let instrs: Vec<(usize, Instruction)> = InstructionIterator::new(bytecode)
        .map(|(pc, _op, ins)| (pc, ins)).collect();
    if instrs.is_empty() { return None; }
    if !validate_instruction_bounds(&instrs, entry_pc, register_count) { return None; }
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
        let total = register_file_len(register_count);
        let slots: Vec<_> = (0..total).map(|_| {
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 0))
        }).collect();
        for (i, s) in slots.iter().enumerate() {
            let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
            b.ins().stack_store(types::I64, v, *s, 0);
        }
        { let z=b.ins().f64const(0.0); b.ins().stack_store(types::I64, z, slots[register_count+SAFEPOINT_SLOT], 0); }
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
                GetArgument{index,dst} => { let i = usize::from(*index); let v = if i < MAX_ARGS { load(&mut b,&slots,register_count+66+i) } else { b.ins().f64const(0.0) }; b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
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
                    // Adjacent copy: root the same object under the
                    // copy destination too (two-dst alloc).
                    let d2 = match instrs.get(idx + 1).map(|(_, n)| n) {
                        Some(Move{dst: d2, src}) if reg(*src) == reg(*dst) => reg(*d2) as i64,
                        _ => -1,
                    };
                    let d2 = b.ins().iconst(types::I64, d2);
                    b.ins().call(al_ref, &[d, d2]);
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
                        let cnt = load(&mut b,&slots,register_count+SAFEPOINT_SLOT);
                        let one = b.ins().f64const(1.0);
                        let cnt = b.ins().fadd(cnt, one);
                        b.ins().stack_store(types::I64, cnt, slots[register_count+SAFEPOINT_SLOT], 0);
                        let interval = b.ins().f64const(SAFEPOINT_INTERVAL as f64);
                        let due = b.ins().fcmp(FCC::GreaterThanOrEqual, cnt, interval);
                        let sp = b.create_block();
                        b.ins().brif(due, sp, &[], next, &[]);
                        b.switch_to_block(sp);
                        { let z=b.ins().f64const(0.0); b.ins().stack_store(types::I64, z, slots[register_count+SAFEPOINT_SLOT], 0); }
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
                    b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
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
        let dpc = b.ins().stack_load(types::I64, types::F64, slots[register_count+DEOPT_SLOT], 0);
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
    Some(Compiled { _module: module, func, register_count })
}


