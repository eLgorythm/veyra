use boa_engine::jit_internals::{Bytecode, Instruction, InstructionIterator};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MachMemFlags, StackSlotData, StackSlotKind, Value};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module};
use std::collections::HashMap;
use crate::gc::{jit_safepoint, SAFEPOINT_INTERVAL};
use crate::helper::{jit_alloc, jit_define_property, jit_get_index, jit_get_length, jit_get_property, jit_mod, jit_set_property};
use crate::guard::validate_instruction_bounds;
use crate::deadalloc::dead_alloc_sites;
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
    // JIT22: masked kinds 1..=4 are exactly top-16 0xFFF9..=0xFFFC
    // (sign+exponent+quiet 0xFFF8 | kind). Range check: 3 ops
    // instead of mask+compare+kind extract (was ~9 per operand,
    // paid twice per comparison/strict-eq).
    let bits = b.ins().bitcast(types::I64, MachMemFlags::new(), v);
    let top = b.ins().ushr_imm(bits, 48);
    let ge = b.ins().icmp_imm(IntCC::UnsignedGreaterThanOrEqual, top, 0xFFF9);
    let le = b.ins().icmp_imm(IntCC::UnsignedLessThanOrEqual, top, 0xFFFC);
    b.ins().band(ge, le)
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
pub fn compile_osr(bytecode: &Bytecode, bytecode_len: usize, register_count: usize, entry_pc: Option<usize>) -> Option<Compiled> { compile_osr_masked(bytecode, bytecode_len, register_count, entry_pc, 0, 0) }
/// JIT27b: budget is a runtime slot, not a codegen constant.
/// The caller writes it as f64 into `regs[rc + SAFEPOINT_SLOT]`
/// before the run (+inf = uncounted; finite values are exact up
/// to 2^53, the fork's A5 accounting domain) and native exit
/// writes the remaining budget back into the same slot. One
/// compiled tier therefore serves every RuntimeLimit, so the
/// tier cache key no longer carries budget.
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
            |StoreFloat{..}|StoreDouble{..}|Add{..}|Sub{..}|Mul{..}|Div{..}|Mod{..}
            |Inc{..}|Dec{..}|Neg{..}|Pos{..}|Move{..}
            |LessThan{..}|LessThanOrEq{..}|GreaterThan{..}|GreaterThanOrEq{..}
            |Eq{..}|StrictEq{..}|NotEq{..}|StrictNotEq{..}
            |Jump{..}|JumpIfTrue{..}|JumpIfFalse{..}
            |JumpIfNotLessThan{..}|JumpIfNotLessThanOrEqual{..}
            |JumpIfNotGreaterThan{..}|JumpIfNotGreaterThanOrEqual{..}|JumpIfNotEqual{..}
            |IncrementLoopIteration|Return|GetPropertyByName{..}|GetLengthProperty{..}|GetPropertyByValue{..}|SetPropertyByName{..}|DefineOwnPropertyByName{..}|StoreEmptyObject{..}|StoreUndefined{..}|StoreNull{..}|StoreNan{..}|StoreTrue{..}|StoreFalse{..}|CheckReturn|GetArgument{..}|PushFromRegister{..}|PopIntoRegister{..}|SetAccumulator{..}|SetRegisterFromAccumulator{..} => {}
            _ => return None,
        }
    }
    // JIT-25 dead-alloc tier-1: sites provably unobserved skip the
    // helper entirely (undefined sentinel, no root, no force debt).
    let entry_idx = instrs.iter().position(|(pc, _)| *pc == entry_pc.unwrap_or(instrs[0].0)).unwrap_or(0);
    let dead_sites = dead_alloc_sites(&instrs, entry_idx, register_count);
    let mut flag_builder = settings::builder();
    flag_builder.set("use_colocated_libcalls", "false").ok()?;
    flag_builder.set("is_pic", "false").ok()?;
    flag_builder.set("opt_level", "speed").ok()?;
    let isa_builder = cranelift_native::builder().ok()?;
    let isa = isa_builder.finish(settings::Flags::new(flag_builder)).ok()?;
    let frontend_config = isa.frontend_config();
    let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
    builder.symbol("veyra_jit_safepoint", jit_safepoint as *const u8);
    builder.symbol("veyra_jit_alloc", jit_alloc as *const u8);
    builder.symbol("veyra_jit_get_property", jit_get_property as *const u8);
    builder.symbol("veyra_jit_set_property", jit_set_property as *const u8);
    builder.symbol("veyra_jit_define_property", jit_define_property as *const u8);
    builder.symbol("veyra_jit_get_length", jit_get_length as *const u8);
    builder.symbol("veyra_jit_get_index", jit_get_index as *const u8);
    builder.symbol("veyra_jit_mod", jit_mod as *const u8);
    let mut module = JITModule::new(builder);
    let mut sp_sig = module.make_signature();
    for _ in 0..4 { sp_sig.params.push(AbiParam::new(types::I64)); }
    sp_sig.returns.push(AbiParam::new(types::I64));
    let sp_id = module.declare_function("veyra_jit_safepoint", Linkage::Import, &sp_sig).ok()?;
    let mut al_sig = module.make_signature();
    al_sig.params.push(AbiParam::new(types::I64));
    al_sig.params.push(AbiParam::new(types::I64));
    al_sig.returns.push(AbiParam::new(types::I64));
    let al_id = module.declare_function("veyra_jit_alloc", Linkage::Import, &al_sig).ok()?;
    let mut gp_sig = module.make_signature();
    gp_sig.params.push(AbiParam::new(types::F64));
    gp_sig.params.push(AbiParam::new(types::I64));
    gp_sig.returns.push(AbiParam::new(types::F64));
    let gp_id = module.declare_function("veyra_jit_get_property", Linkage::Import, &gp_sig).ok()?;
    let mut st_sig = module.make_signature();
    st_sig.params.push(AbiParam::new(types::F64));
    st_sig.params.push(AbiParam::new(types::F64));
    st_sig.params.push(AbiParam::new(types::I64));
    st_sig.returns.push(AbiParam::new(types::I64));
    let st_id = module.declare_function("veyra_jit_set_property", Linkage::Import, &st_sig).ok()?;
    let df_id = module.declare_function("veyra_jit_define_property", Linkage::Import, &st_sig).ok()?;
    // JIT-27b: length shares the get-by-name signature (f64,i64)->f64.
    let gl_id = module.declare_function("veyra_jit_get_length", Linkage::Import, &gp_sig).ok()?;
    let mut gi_sig = module.make_signature();
    for _ in 0..3 { gi_sig.params.push(AbiParam::new(types::F64)); }
    gi_sig.returns.push(AbiParam::new(types::F64));
    let gi_id = module.declare_function("veyra_jit_get_index", Linkage::Import, &gi_sig).ok()?;
    let mut md_sig = module.make_signature();
    md_sig.params.push(AbiParam::new(types::F64));
    md_sig.params.push(AbiParam::new(types::F64));
    md_sig.returns.push(AbiParam::new(types::F64));
    let md_id = module.declare_function("veyra_jit_mod", Linkage::Import, &md_sig).ok()?;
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
        let gp_ref = module.declare_func_in_func(gp_id, b.func);
        let st_ref = module.declare_func_in_func(st_id, b.func);
        let df_ref = module.declare_func_in_func(df_id, b.func);
        let gl_ref = module.declare_func_in_func(gl_id, b.func);
        let gi_ref = module.declare_func_in_func(gi_id, b.func);
        let md_ref = module.declare_func_in_func(md_id, b.func);
        // Spill-all: one stack slot per register, loaded from / stored to regs[].
        let total = register_file_len(register_count);
        // A5: one native-only budget slot past the register file.
        // slots[total] = runtime budget i64, slots[total + 1] =
        // budget-was-+inf flag (exit writeback must stay +inf so
        // the fork never derives consumed from a capped value).
        let slots: Vec<_> = (0..=total + 1).map(|_| {
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 0))
        }).collect();
        // JIT22: entry loads only regs+acc+sp+args. Operand stack
        // lives in regs memory (Push/Pop address it directly) and
        // deopt/safepoint slots are overwritten below, so loading
        // all rc+100 slots was ~65 dead loads per native run.
        for i in (0..=register_count).chain([register_count+65]).chain(register_count+66..register_count+98) {
            let v = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, (i * 8) as i32);
            b.ins().stack_store(types::I64, v, slots[i], 0);
        }
        { let z=b.ins().iconst(types::I64, 0); b.ins().stack_store(types::I64, z, slots[register_count+SAFEPOINT_SLOT], 0); }
        // A5 budget as i64 (JIT22: integer back-edge, no f64 ops),
        // loaded from the runtime slot regs[rc + SAFEPOINT_SLOT].
        // +inf (uncounted, incl. fork budgets > 2^53) caps at
        // i64::MAX; NaN/negative crafted slots saturate to <= 0
        // and deopt at the first back-edge, never run unbounded.
        { let bf = b.ins().load(types::F64, MachMemFlags::new(), regs_ptr, ((register_count + SAFEPOINT_SLOT) * 8) as i32);
          let inf = b.ins().f64const(f64::INFINITY);
          let is_inf = b.ins().fcmp(cranelift_codegen::ir::condcodes::FloatCC::Equal, bf, inf);
          let sat = b.ins().fcvt_to_sint_sat(types::I64, bf);
          let max = b.ins().iconst(types::I64, i64::MAX);
          let bv = b.ins().select(is_inf, max, sat);
          b.ins().stack_store(types::I64, bv, slots[total], 0);
          let one = b.ins().iconst(types::I64, 1);
          let zero = b.ins().iconst(types::I64, 0);
          let flag = b.ins().select(is_inf, one, zero);
          b.ins().stack_store(types::I64, flag, slots[total + 1], 0); }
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
                    Add{dst,..}|Sub{dst,..}|Mul{dst,..}|Div{dst,..}|Mod{dst,..}|Inc{dst,..}|Dec{dst,..}|Move{dst,..}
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
            // JIT-27b: shared helper-result sentinel handling for
            // length/index (same top-16 masked/kind-5 range as the
            // JIT-23 get): masked result deopts at this pc before
            // dst is written, plain numeric stores and continues.
            macro_rules! helper_result { ($v:expr, $dst:expr) => {{
                let v = $v;
                let bits = b.ins().bitcast(types::I64, MachMemFlags::new(), v);
                let top = b.ins().ushr_imm(bits, 48);
                let ge = b.ins().icmp_imm(IntCC::UnsignedGreaterThanOrEqual, top, 0xFFF9);
                let le = b.ins().icmp_imm(IntCC::UnsignedLessThanOrEqual, top, 0xFFFD);
                let bad_flag = b.ins().band(ge, le);
                let good = b.create_block(); let bad = b.create_block();
                b.ins().brif(bad_flag, bad, &[], good, &[]);
                b.switch_to_block(bad);
                let pcv = b.ins().f64const(*pc as f64);
                b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                b.ins().jump(exit, &[]);
                b.switch_to_block(good);
                b.ins().stack_store(types::I64, v, slots[reg(*$dst)], 0);
                b.ins().jump(next, &[]);
            }}}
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
                Mod{dst,lhs,rhs} => {
                    // JIT-27b: no Cranelift f64 frem; helper is the
                    // exact platform fmod (fork rem_fast). Operand
                    // numeric by guard, result always numeric.
                    let lv = load(&mut b,&slots,reg(*lhs));
                    let rv = load(&mut b,&slots,reg(*rhs));
                    let call = b.ins().call(md_ref, &[lv, rv]);
                    let v = b.inst_results(call)[0];
                    b.ins().stack_store(types::I64, v, slots[reg(*dst)], 0);
                    b.ins().jump(next, &[]);
                }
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
                GetPropertyByName{dst,value,ic_index} => {
                    // JIT-23: helper reads numeric data property or
                    // returns masked/kind-5 sentinel; anything masked
                    // deopts at this pc (interpreter re-executes with
                    // full [[Get]]; the helper ran no user code).
                    let recv = load(&mut b,&slots,reg(*value));
                    let ic = b.ins().iconst(types::I64, usize::from(*ic_index) as i64);
                    let call = b.ins().call(gp_ref, &[recv, ic]);
                    let v = b.inst_results(call)[0];
                    let bits = b.ins().bitcast(types::I64, MachMemFlags::new(), v);
                    let top = b.ins().ushr_imm(bits, 48);
                    let ge = b.ins().icmp_imm(IntCC::UnsignedGreaterThanOrEqual, top, 0xFFF9);
                    let le = b.ins().icmp_imm(IntCC::UnsignedLessThanOrEqual, top, 0xFFFD);
                    let bad_flag = b.ins().band(ge, le);
                    let good = b.create_block(); let bad = b.create_block();
                    b.ins().brif(bad_flag, bad, &[], good, &[]);
                    b.switch_to_block(bad);
                    let pcv = b.ins().f64const(*pc as f64);
                    b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                    b.ins().jump(exit, &[]);
                    b.switch_to_block(good);
                    b.ins().stack_store(types::I64, v, slots[reg(*dst)], 0);
                    b.ins().jump(next, &[]);
                }
                GetLengthProperty{dst,value,ic_index} => {
                    // JIT-27b: helper reads array/string/ordinary
                    // numeric length or returns the sentinel;
                    // masked deopts at this pc, interpreter
                    // re-executes get_by_name::<true> exactly.
                    let recv = load(&mut b,&slots,reg(*value));
                    let ic = b.ins().iconst(types::I64, usize::from(*ic_index) as i64);
                    let call = b.ins().call(gl_ref, &[recv, ic]);
                    helper_result!(b.inst_results(call)[0], dst);
                }
                GetPropertyByValue{dst,key,receiver,object} => {
                    // JIT-27b: all argument slots load before the
                    // call, so dst aliasing key/receiver/object is
                    // safe. Helper returns dense numeric element
                    // or the sentinel; masked deopts at this pc.
                    let recv = load(&mut b,&slots,reg(*receiver));
                    let obj = load(&mut b,&slots,reg(*object));
                    let k = load(&mut b,&slots,reg(*key));
                    let call = b.ins().call(gi_ref, &[recv, obj, k]);
                    helper_result!(b.inst_results(call)[0], dst);
                }
                SetPropertyByName{value,object,ic_index} => {
                    // JIT-25/26: helper stores own data writable or
                    // creates after a permitting proto walk, else
                    // returns 1 before any write; deopt at this pc,
                    // interpreter re-executes [[Set]] exactly.
                    let recv = load(&mut b,&slots,reg(*object));
                    let val = load(&mut b,&slots,reg(*value));
                    let ic = b.ins().iconst(types::I64, usize::from(*ic_index) as i64);
                    let call = b.ins().call(st_ref, &[recv, val, ic]);
                    let status = b.inst_results(call)[0];
                    let bad_flag = b.ins().icmp_imm(IntCC::NotEqual, status, 0);
                    let good = b.create_block(); let bad = b.create_block();
                    b.ins().brif(bad_flag, bad, &[], good, &[]);
                    b.switch_to_block(bad);
                    let pcv = b.ins().f64const(*pc as f64);
                    b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                    b.ins().jump(exit, &[]);
                    b.switch_to_block(good);
                    b.ins().jump(next, &[]);
                }
                DefineOwnPropertyByName{object,value,name_index} => {
                    // JIT-26: helper creates/overwrites own data
                    // w/e/c by constant name or returns 1 before any
                    // write; deopt at this pc, interpreter
                    // re-executes [[DefineOwnProperty]] exactly.
                    let recv = load(&mut b,&slots,reg(*object));
                    let val = load(&mut b,&slots,reg(*value));
                    let ni = b.ins().iconst(types::I64, usize::from(*name_index) as i64);
                    let call = b.ins().call(df_ref, &[recv, val, ni]);
                    let status = b.inst_results(call)[0];
                    let bad_flag = b.ins().icmp_imm(IntCC::NotEqual, status, 0);
                    let good = b.create_block(); let bad = b.create_block();
                    b.ins().brif(bad_flag, bad, &[], good, &[]);
                    b.switch_to_block(bad);
                    let pcv = b.ins().f64const(*pc as f64);
                    b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                    b.ins().jump(exit, &[]);
                    b.switch_to_block(good);
                    b.ins().jump(next, &[]);
                }
                StoreEmptyObject{dst} if dead_sites.contains(&idx) => {
                    let v=b.ins().f64const(boa_engine::jit_internals::masked_nan(3, 0));
                    b.ins().stack_store(types::I64, v,slots[reg(*dst)],0);
                    b.ins().jump(next,&[]);
                }
                StoreEmptyObject{dst} => {
                    // JIT-21: no spill/reload around alloc. regs[] is
                    // never scanned by GC (masked payloads only; roots
                    // live in HELPER_ROOTS/ENTRY_ROOTS + frame
                    // originals) and the helper reads no slot, so the
                    // stack slots stay authoritative until exit/deopt
                    // spill. This was ~2*(rc+36) memory ops per alloc.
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
                // JIT-25 StoreNull micro-unlock: kind-3 payload 1 (A16).
                StoreNull{dst} => { let v=b.ins().f64const(boa_engine::jit_internals::masked_nan(3, 1)); b.ins().stack_store(types::I64, v,slots[reg(*dst)],0); b.ins().jump(next,&[]); }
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
                        let bud = b.ins().stack_load(types::I64, types::I64, slots[total], 0);
                        let exhausted = b.ins().icmp_imm(IntCC::SignedLessThanOrEqual, bud, 0);
                        let bdeopt = b.create_block();
                        let bok = b.create_block();
                        b.ins().brif(exhausted, bdeopt, &[], bok, &[]);
                        b.switch_to_block(bdeopt);
                        let pcv = b.ins().f64const(*pc as f64);
                        b.ins().stack_store(types::I64, pcv, slots[register_count+DEOPT_SLOT], 0);
                        b.ins().jump(exit, &[]);
                        b.switch_to_block(bok);
                        let bud = b.ins().iadd_imm(bud, -1);
                        b.ins().stack_store(types::I64, bud, slots[total], 0);
                        let cnt = b.ins().stack_load(types::I64, types::I64, slots[register_count+SAFEPOINT_SLOT], 0);
                        let cnt = b.ins().iadd_imm(cnt, 1);
                        b.ins().stack_store(types::I64, cnt, slots[register_count+SAFEPOINT_SLOT], 0);
                        let due = b.ins().icmp_imm(IntCC::SignedGreaterThanOrEqual, cnt, SAFEPOINT_INTERVAL as i64);
                        let sp = b.create_block();
                        b.ins().brif(due, sp, &[], next, &[]);
                        b.switch_to_block(sp);
                        { let z=b.ins().iconst(types::I64, 0); b.ins().stack_store(types::I64, z, slots[register_count+SAFEPOINT_SLOT], 0); }
                        // JIT-21: spill only regs+acc+sp (live kind-1
                        // payload scan set; operand stack already in
                        // regs memory, args cannot hold helper
                        // payloads). Helper prunes dead roots, forces
                        // GC, modifies no slot: no reload needed.
                        for i in (0..=register_count).chain([register_count+65]) { let sl = &slots[i];
                            let v = b.ins().stack_load(types::I64, types::F64, *sl, 0);
                            b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
                        }
                        let mr = b.ins().iconst(types::I64, mask_regs as i64);
                        let ma = b.ins().iconst(types::I64, i64::from(mask_args));
                        let rcv = b.ins().iconst(types::I64, register_count as i64);
                        b.ins().call(sp_ref, &[mr, ma, regs_ptr, rcv]);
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
        // JIT22: exit stores regs+acc+sp+deopt only; argument area
        // is entry-only (fork restores regs/acc/operand, never args).
        for i in (0..=register_count).chain([register_count+65, register_count+DEOPT_SLOT]) { let s = &slots[i]; // A7: operand area excluded
            let v = b.ins().stack_load(types::I64, types::F64, *s, 0);
            b.ins().store(MachMemFlags::new(), v, regs_ptr, (i * 8) as i32);
        }
        // A5: budget remaining writeback (safepoint slot, exit only)
        // so the fork can advance frame loop count by consumed budget.
        { let bud=b.ins().stack_load(types::I64, types::I64, slots[total], 0);
          let finite = b.ins().fcvt_from_sint(types::F64, bud);
          let flag = b.ins().stack_load(types::I64, types::I64, slots[total + 1], 0);
          let zero = b.ins().iconst(types::I64, 0);
          let was_inf = b.ins().icmp(IntCC::NotEqual, flag, zero);
          let inf = b.ins().f64const(f64::INFINITY);
          let budf = b.ins().select(was_inf, inf, finite);
          b.ins().store(MachMemFlags::new(), budf, regs_ptr, ((register_count+SAFEPOINT_SLOT)*8) as i32); }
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


