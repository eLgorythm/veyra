use boa_engine::jit_internals::{Bytecode, Instruction, InstructionIterator};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MachMemFlags, StackSlotData, StackSlotKind, Value};
use cranelift_codegen::ir::condcodes::IntCC;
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

/// True (i8) iff v is a kind-nibble masked NaN (kind 1..=4).
fn is_masked(b: &mut FunctionBuilder, v: Value) -> Value {
    let bits = b.ins().bitcast(types::I64, MachMemFlags::new(), v);
    let hi = b.ins().band_imm(bits, boa_engine::jit_internals::MASKED_NAN_BASE as i64);
    let base = b.ins().iconst(types::I64, boa_engine::jit_internals::MASKED_NAN_BASE as i64);
    let hi_ok = b.ins().icmp(IntCC::Equal, hi, base);
    let kind = b.ins().ushr_imm(bits, 48);
    let kind = b.ins().band_imm(kind, 0x7);
    let ge1 = b.ins().icmp_imm(IntCC::UnsignedGreaterThanOrEqual, kind, 1);
    let le4 = b.ins().icmp_imm(IntCC::UnsignedLessThanOrEqual, kind, 4);
    let k_ok = b.ins().band(ge1, le4);
    b.ins().band(hi_ok, k_ok)
}
/// Store boolean c as kind-4 masked NaN (payload 0/1) into slot.
fn store_bool(b: &mut FunctionBuilder, slots: &[cranelift_codegen::ir::StackSlot], dst: usize, c: Value) {
    let one = b.ins().iconst(types::I64, 1);
    let zero = b.ins().iconst(types::I64, 0);
    let payload = b.ins().select(c, one, zero);
    let base = b.ins().iconst(types::I64, (boa_engine::jit_internals::MASKED_NAN_BASE | (4 << 48)) as i64);
    let bits = b.ins().bor(base, payload);
    let v = b.ins().bitcast(types::F64, MachMemFlags::new(), bits);
    b.ins().stack_store(types::I64, v, slots[dst], 0);
}

/// Compile if every instruction is in the arithmetic subset; else None.
pub fn compile(bytecode: &Bytecode, bytecode_len: usize, register_count: usize) -> Option<Compiled> {
    compile_osr(bytecode, bytecode_len, register_count, None)
}
/// OSR compile: entry jumps to `entry_pc` block instead of first pc.
/// Register layout total register_file_len(rc)=rc+100: regs, acc@rc,
/// 64 stack, sp@rc+65, args@rc+66..rc+98, deopt@rc+98, safepoint@rc+99.
pub fn compile_osr(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>) -> Option<Compiled> { compile_osr_masked(bytecode, bytecode_len, register_count, entry_pc, 0, 0, u64::MAX) }
pub fn compile_osr_masked(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>, mask_regs: u64, mask_args: u32, budget: u64) -> Option<Compiled> {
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
            |IncrementLoopIteration|Return|StoreEmptyObject{..}|StoreUndefined{..}|StoreNan{..}|StoreTrue{..}|StoreFalse{..}|CheckReturn|GetArgument{..}|PushFromRegister{..}|PopIntoRegister{..}|SetAccumulator{..}|SetRegisterFromAccumulator{..} => {}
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
        // A5: one native-only budget slot past the register file.
        let slots: Vec<_> = (0..=total).map(|_| {
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 0))
        }).collect();
        for (i, s) in slots[..total].iter().enumerate() {
            let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
            b.ins().stack_store(types::I64, v, *s, 0);
        }
        { let z=b.ins().f64const(0.0); b.ins().stack_store(types::I64, z, slots[register_count+SAFEPOINT_SLOT], 0); }
        // A5 budget: exact integer f64 up to 2^53; larger = infinity.
        { let bv = if budget <= (1u64 << 53) { budget as f64 } else { f64::INFINITY };
          let v=b.ins().f64const(bv); b.ins().stack_store(types::I64, v, slots[total], 0); }
        // A4: deopt slot sentinel = plain NaN (no deopt). A deopt
        // stores its pc (0 included); exit status reads the sentinel,
        // never pc != 0, so deopt at pc 0 is not read as Completed.
        { let n=b.ins().f64const(f64::NAN); b.ins().stack_store(types::I64, n, slots[register_count+DEOPT_SLOT], 0); }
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
                // A3: comparison result is boolean kind-4, not 1.0/0.0.
                // Masked operand (bool/object/undefined) -> deopt spill
                // at this pc; interpreter re-executes with real values.
                let lv = load(&mut b, &slots, reg(*$l));
                let rv = load(&mut b, &slots, reg(*$r));
                let m = { let a = is_masked(&mut b, lv); let bb = is_masked(&mut b, rv); b.ins().bor(a, bb) };
                let good = b.create_block(); let bad = b.create_block();
                b.ins().brif(m, bad, &[], good, &[]);
                b.switch_to_block(bad);
                let pcv = b.ins().f64const(*pc as f64);
                b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                b.ins().jump(exit, &[]);
                b.switch_to_block(good);
                let c = b.ins().fcmp($cc, lv, rv);
                store_bool(&mut b, &slots, reg(*$dst), c);
                b.ins().jump(next, &[]);
            }}}
            macro_rules! strict_cmp { ($dst:expr,$l:expr,$r:expr,$neg:expr) => {{
                // A3 StrictEq guard: masked-aware. Bits equal + masked
                // = same root/bool/undefined identity; masked vs numeric
                // never strict-equal; numeric uses fcmp (+0===-0, NaN!==NaN).
                let lv = load(&mut b, &slots, reg(*$l));
                let rv = load(&mut b, &slots, reg(*$r));
                let lb = b.ins().bitcast(types::I64, MachMemFlags::new(), lv);
                let rb = b.ins().bitcast(types::I64, MachMemFlags::new(), rv);
                let bits_eq = b.ins().icmp(IntCC::Equal, lb, rb);
                let lm = is_masked(&mut b, lv);
                let rm = is_masked(&mut b, rv);
                let both_masked = b.ins().band(lm, rm);
                let masked_eq = b.ins().band(bits_eq, both_masked);
                let any_masked = b.ins().bor(lm, rm);
                let num_eq = b.ins().fcmp(FCC::Equal, lv, rv);
                let zero8 = b.ins().iconst(types::I8, 0);
                let num_eq = b.ins().select(any_masked, zero8, num_eq);
                let eq = b.ins().bor(masked_eq, num_eq);
                let c = if $neg { let one8 = b.ins().iconst(types::I8, 1); b.ins().bxor(eq, one8) } else { eq };
                store_bool(&mut b, &slots, reg(*$dst), c);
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
                Eq{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::Equal),
                NotEq{dst,lhs,rhs} => cmp!(dst,lhs,rhs,FCC::NotEqual),
                StrictEq{dst,lhs,rhs} => strict_cmp!(dst,lhs,rhs,false),
                StrictNotEq{dst,lhs,rhs} => strict_cmp!(dst,lhs,rhs,true),
                Jump{address} => { b.ins().jump(blocks[&(address.as_u32() as usize)],&[]); }
                JumpIfTrue{address,value}|JumpIfFalse{address,value} => {
                    // Masked truthiness (A16): kind3 undefined=false,
                    // kind4 payload, kind1 helper object=true, kind2
                    // entry = ENTRY_TRUTHY_BIT (null/false/""/0n are
                    // falsy entry roots, not objects). Numeric: nz && !NaN.
                    let v=load(&mut b,&slots,reg(*value)); let z=b.ins().f64const(0.0);
                    let nz=b.ins().fcmp(FCC::NotEqual,v,z);
                    let nn=b.ins().fcmp(FCC::Equal,v,v);
                    let num_c=b.ins().band(nz,nn);
                    let bits=b.ins().bitcast(types::I64, MachMemFlags::new(), v);
                    let kind=b.ins().ushr_imm(bits,48); let kind=b.ins().band_imm(kind,0x7);
                    let payload=b.ins().band_imm(bits,boa_engine::jit_internals::MASKED_PAYLOAD_MASK as i64);
                    let is4=b.ins().icmp_imm(IntCC::Equal,kind,4);
                    let is3=b.ins().icmp_imm(IntCC::Equal,kind,3);
                    let is2=b.ins().icmp_imm(IntCC::Equal,kind,2);
                    let pay_nz=b.ins().icmp_imm(IntCC::NotEqual,payload,0);
                    let entry_truthy=b.ins().ushr_imm(payload,47);
                    let entry_truthy=b.ins().icmp_imm(IntCC::NotEqual,entry_truthy,0);
                    let one8=b.ins().iconst(types::I8,1); let zero8=b.ins().iconst(types::I8,0);
                    let masked_c=b.ins().select(is3,zero8,one8);
                    let masked_c=b.ins().select(is2,entry_truthy,masked_c);
                    let masked_c=b.ins().select(is4,pay_nz,masked_c);
                    let m=is_masked(&mut b,v);
                    let truthy=b.ins().select(m,masked_c,num_c);
                    let c=if matches!(ins, JumpIfTrue{..}) { truthy } else { b.ins().bxor(truthy,one8) };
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
                    // A7: fractional sp names no slot; deopt, never trunc.
                    let spi0=b.ins().fcvt_to_sint(types::I64, sp);
                    let spb=b.ins().fcvt_from_sint(types::F64, spi0);
                    let int_ok=b.ins().fcmp(FCC::Equal,sp,spb);
                    let ok=b.ins().band(ge,lt); let ok=b.ins().band(ok,int_ok);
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
                    let spi0=b.ins().fcvt_to_sint(types::I64, sp);
                    let spb=b.ins().fcvt_from_sint(types::F64, spi0);
                    let int_ok=b.ins().fcmp(FCC::Equal,sp,spb);
                    let ok=b.ins().band(gt,le); let ok=b.ins().band(ok,int_ok);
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
                    for i in (0..=register_count).chain(register_count+65..total) { let sl = &slots[i]; // A7: operand area excluded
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
                    let call = b.ins().call(al_ref, &[d, d2]);
                    let idx = b.inst_results(call)[0];
                    for i in (0..=register_count).chain(register_count+65..total) { let sl = &slots[i]; // A7: operand area excluded
                        let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
                        b.ins().stack_store(types::I64, v, *sl, 0);
                    }
                    // A4 overflow guard: index >= 2^48 (incl. -1
                    // sentinel) deopts at this pc instead of
                    // truncating into a colliding payload.
                    let lim = b.ins().iconst(types::I64, boa_engine::jit_internals::MASKED_PAYLOAD_LIMIT as i64);
                    let over = b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, idx, lim);
                    let good = b.create_block(); let bad = b.create_block();
                    b.ins().brif(over, bad, &[], good, &[]);
                    b.switch_to_block(bad);
                    let pcv = b.ins().f64const(*pc as f64);
                    b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                    b.ins().jump(exit, &[]);
                    b.switch_to_block(good);
                    // A1: fresh payload from unique append index.
                    let idx = b.ins().band_imm(idx, boa_engine::jit_internals::MASKED_PAYLOAD_MASK as i64);
                    let base = b.ins().iconst(types::I64, (boa_engine::jit_internals::MASKED_NAN_BASE | (1 << 48)) as i64);
                    let bits = b.ins().bor(base, idx);
                    let nan = b.ins().bitcast(types::F64, MachMemFlags::new(), bits);
                    b.ins().stack_store(types::I64, nan,slots[reg(*dst)],0);
                    b.ins().jump(next,&[]);
                }
                StoreUndefined{dst} => { let v=b.ins().f64const(boa_engine::jit_internals::masked_nan(3, 0)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreNan{dst} => { let v=b.ins().f64const(f64::NAN); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreTrue{dst} => { let v=b.ins().f64const(boa_engine::jit_internals::masked_nan(4, 1)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                StoreFalse{dst} => { let v=b.ins().f64const(boa_engine::jit_internals::masked_nan(4, 0)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
                CheckReturn => { b.ins().jump(next,&[]); } // A10 handled at Completed escape: interpreter runs CheckReturn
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
                        // A5: consume one budget per Increment execution;
                        // exhausted -> deopt at this pc, interpreter throws
                        // RuntimeLimit exactly (prev = max+1). NaN deopt
                        // above does not consume, interpreter counts it.
                        let bud = load(&mut b,&slots,total);
                        let z = b.ins().f64const(0.0);
                        let exhausted = b.ins().fcmp(FCC::LessThanOrEqual, bud, z);
                        let bdeopt = b.create_block();
                        let bok = b.create_block();
                        b.ins().brif(exhausted, bdeopt, &[], bok, &[]);
                        b.switch_to_block(bdeopt);
                        let pcv = b.ins().f64const(*pc as f64);
                        b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                        b.ins().jump(exit, &[]);
                        b.switch_to_block(bok);
                        let one_b = b.ins().f64const(1.0);
                        let bud = b.ins().fsub(bud, one_b);
                        b.ins().stack_store(types::I64, bud, slots[total], 0);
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
                        for i in (0..=register_count).chain(register_count+65..total) { let sl = &slots[i]; // A7: operand area excluded
                            let v = b.ins().stack_load(types::I64, types::F64, *sl, 0);
                            b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
                        }
                        let mr = b.ins().iconst(types::I64, mask_regs as i64);
                        let ma = b.ins().iconst(types::I64, i64::from(mask_args));
                        b.ins().call(sp_ref, &[mr, ma]);
                        for i in (0..=register_count).chain(register_count+65..total) { let sl = &slots[i]; // A7: operand area excluded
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
        for i in (0..=register_count).chain(register_count+65..total) { let s = &slots[i]; // A7: operand area excluded
            let v = b.ins().stack_load(types::I64, types::F64, *s, 0);
            b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
        }
        // A5: budget remaining writeback (safepoint slot, exit only)
        // so the fork can advance frame loop count by consumed budget.
        { let bud=b.ins().stack_load(types::I64, types::F64, slots[total], 0);
          b.ins().store(MachMemFlags::new(), bud, regs_ptr, ((register_count+SAFEPOINT_SLOT)*8) as i32); }
        let dpc = b.ins().stack_load(types::I64, types::F64, slots[register_count+DEOPT_SLOT], 0);
        // A4: deopt iff slot is not the NaN sentinel (pc 0 counts).
        let is_deopt = b.ins().fcmp(cranelift_codegen::ir::condcodes::FloatCC::Equal, dpc, dpc);
        let one = b.ins().iconst(types::I32, 1);
        let z32 = b.ins().iconst(types::I32, 0);
        let status = b.ins().select(is_deopt, one, z32);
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


