use boa_engine::jit_internals::{CodeBlock, Instruction, InstructionIterator};
use crate::compile::reg;
use crate::{MAX_ARGS, MAX_REGISTERS, STACK_SLOTS};
use std::collections::HashSet;


/// Bounds validation before guard/codegen: entry pc and every jump
/// target must be instruction pcs, every register operand of the
/// supported subset must be < register_count (<= MAX_REGISTERS),
/// GetArgument index < MAX_ARGS. False = bail to interpreter;
/// never index a slot on unvalidated operands.
pub fn validate_instruction_bounds(
    instrs: &[(usize, Instruction)],
    entry_pc: Option<usize>,
    register_count: usize,
) -> bool {
    if register_count > MAX_REGISTERS || instrs.is_empty() { return false; }
    let pcs: HashSet<usize> = instrs.iter().map(|(pc, _)| *pc).collect();
    if let Some(e) = entry_pc { if !pcs.contains(&e) { return false; } }
    let ok = |r: &boa_engine::jit_internals::RegisterOperand| reg(*r) < register_count;
    for (_, ins) in instrs {
        use Instruction::*;
        let valid = match ins {
            StoreZero{dst}|StoreOne{dst}|StoreInt8{dst,..}|StoreInt16{dst,..}
            |StoreInt32{dst,..}|StoreFloat{dst,..}|StoreDouble{dst,..}
            |StoreUndefined{dst}|StoreNull{dst}|StoreNan{dst}|StoreEmptyObject{dst}|StoreTrue{dst}|StoreFalse{dst}
            |PopIntoRegister{dst}|SetRegisterFromAccumulator{dst} => ok(dst),
            Add{dst,lhs,rhs}|Sub{dst,lhs,rhs}|Mul{dst,lhs,rhs}|Div{dst,lhs,rhs}|Mod{dst,lhs,rhs}
            |LessThan{dst,lhs,rhs}|LessThanOrEq{dst,lhs,rhs}
            |GreaterThan{dst,lhs,rhs}|GreaterThanOrEq{dst,lhs,rhs}
            |Eq{dst,lhs,rhs}|StrictEq{dst,lhs,rhs}
            |NotEq{dst,lhs,rhs}|StrictNotEq{dst,lhs,rhs} => ok(dst) && ok(lhs) && ok(rhs),
            Inc{dst,src}|Dec{dst,src}|Move{dst,src} => ok(dst) && ok(src),
            Neg{value}|Pos{value}|PushFromRegister{src: value}
            |SetAccumulator{src: value} => ok(value),
            Jump{address} => pcs.contains(&(address.as_u32() as usize)),
            JumpIfTrue{address,value}|JumpIfFalse{address,value} =>
                ok(value) && pcs.contains(&(address.as_u32() as usize)),
            JumpIfNotLessThan{address,lhs,rhs}|JumpIfNotLessThanOrEqual{address,lhs,rhs}
            |JumpIfNotGreaterThan{address,lhs,rhs}|JumpIfNotGreaterThanOrEqual{address,lhs,rhs}
            |JumpIfNotEqual{address,lhs,rhs} =>
                ok(lhs) && ok(rhs) && pcs.contains(&(address.as_u32() as usize)),
            GetArgument{index,dst} => usize::from(*index) < MAX_ARGS && ok(dst),
            GetPropertyByName{dst,value,..}|GetLengthProperty{dst,value,..} => ok(dst) && ok(value),
            GetPropertyByValue{dst,key,receiver,object} => ok(dst) && ok(key) && ok(receiver) && ok(object),
            SetPropertyByName{value,object,..} => ok(value) && ok(object),
            // JIT-26: name_index itself is validated in guard_check
            // (has the code block) and again by the fork helper's
            // Option constant table.
            DefineOwnPropertyByName{object,value,..} => ok(object) && ok(value),
            IncrementLoopIteration|Return|CheckReturn => true,
            _ => false,
        };
        if !valid { return false; }
    }
    true
}

/// Guard dataflow may-mask; false = Bail if a masked (non-numeric
/// NaN-slot) register/argument may be read.
pub(crate) fn guard_check(cb: &CodeBlock, entry_pc: u32, mask_regs: u64, mask_args: u32, acc_masked: bool, rc: usize) -> bool {
    let instrs: Vec<(usize, Instruction)> = InstructionIterator::new(cb.jit_bytecode())
        .map(|(pc, _op, ins)| (pc, ins)).collect();
    if !validate_instruction_bounds(&instrs, Some(entry_pc as usize), rc) { return false; }
    // JIT-26: DefineOwn name_index must address a string constant;
    // an unvalidated index never reaches the helper.
    for (_, ins) in &instrs {
        if let Instruction::DefineOwnPropertyByName { name_index, .. } = ins {
            if cb.jit_constant_string(usize::from(*name_index)).is_none() { return false; }
        }
    }
    // CFG dataflow may-mask from OSR entry; join = union.
    #[derive(Clone, PartialEq)]
    struct St { may: Vec<bool>, acc: bool, stack: Vec<bool> }
    let init = St { may: (0..rc.max(1)).map(|i| i < rc && (mask_regs >> i) & 1 == 1).collect(),
                    acc: acc_masked, stack: Vec::new() };
    let idx_of: std::collections::HashMap<usize, usize> =
        instrs.iter().enumerate().map(|(i, (pc, _))| (*pc, i)).collect();
    let mut states: Vec<Option<St>> = vec![None; instrs.len()];
    let Some(&entry_idx) = idx_of.get(&(entry_pc as usize)) else { return false };
    states[entry_idx] = Some(init);
    let mut work = vec![entry_idx];
    let mut in_work = vec![false; instrs.len()];
    in_work[entry_idx] = true;
    // Anti-hang cap scaled to the program, not a flat constant:
    // each pop can only grow may-mask state bounded by rc+stack.
    let cap = instrs.len().saturating_mul(rc + 2 + 128);
    let mut steps = 0usize;
    while let Some(i) = work.pop() {
        in_work[i] = false;
        steps += 1;
        if steps > cap { return false; }
        let st = states[i].clone().unwrap();
        let mut out = st.clone();
        let ins = &instrs[i].1;
        use Instruction::*;
        let (reads, write): (Vec<usize>, Option<(usize, bool)>) = match ins {
            Add{dst,lhs,rhs}|Sub{dst,lhs,rhs}|Mul{dst,lhs,rhs}|Div{dst,lhs,rhs}|Mod{dst,lhs,rhs} =>
                (vec![reg(*lhs),reg(*rhs)], Some((reg(*dst), st.may[reg(*lhs)]||st.may[reg(*rhs)]))),
            LessThan{dst,lhs,rhs}|LessThanOrEq{dst,lhs,rhs}|GreaterThan{dst,lhs,rhs}
            |GreaterThanOrEq{dst,lhs,rhs}|Eq{dst,lhs,rhs}|NotEq{dst,lhs,rhs} =>
                (vec![reg(*lhs),reg(*rhs)], Some((reg(*dst), true))),
            // StrictEq guard: masked operands allowed (identity/bool
            // payload compare in native), result bool kind-4 = masked.
            StrictEq{dst,lhs:_,rhs:_}|StrictNotEq{dst,lhs:_,rhs:_} =>
                (vec![], Some((reg(*dst), true))),
            Inc{dst,src}|Dec{dst,src} =>
                (vec![reg(*src)], Some((reg(*dst), st.may[reg(*src)]))),
            Move{dst,src} => (vec![], Some((reg(*dst), st.may[reg(*src)]))),
            Neg{value}|Pos{value} => (vec![reg(*value)], Some((reg(*value), st.may[reg(*value)]))),
            JumpIfTrue{value:_,..}|JumpIfFalse{value:_,..} => (vec![], None),
            JumpIfNotLessThan{lhs,rhs,..}|JumpIfNotLessThanOrEqual{lhs,rhs,..}
            |JumpIfNotGreaterThan{lhs,rhs,..}|JumpIfNotGreaterThanOrEqual{lhs,rhs,..}
            |JumpIfNotEqual{lhs,rhs,..} => (vec![reg(*lhs),reg(*rhs)], None),
            StoreZero{dst}|StoreOne{dst}|StoreInt8{dst,..}|StoreInt16{dst,..}|StoreInt32{dst,..}
            |StoreFloat{dst,..}|StoreDouble{dst,..} => (vec![], Some((reg(*dst), false))),
            StoreUndefined{dst}|StoreNull{dst}|StoreEmptyObject{dst}|StoreTrue{dst}|StoreFalse{dst} => (vec![], Some((reg(*dst), true))),
            StoreNan{dst} => (vec![], Some((reg(*dst), false))),
            GetArgument{index,dst} => {
                let ai = usize::from(*index);
                // A15: masked/missing argument reads as masked
                // (undefined/object), never as numeric.
                (vec![], Some((reg(*dst), ai < 32 && (mask_args >> ai) & 1 == 1)))
            }
            PushFromRegister{src} => { if out.stack.len() >= STACK_SLOTS { return false; } out.stack.push(st.may[reg(*src)]); (vec![], None) }
            PopIntoRegister{dst} => { let m = out.stack.pop().unwrap_or(true); (vec![], Some((reg(*dst), m))) }
            // JIT-23: receiver may be masked (object root); result
            // is numeric-or-deopt in native, so write is unmasked.
            GetPropertyByName{dst,..} => (vec![], Some((reg(*dst), false))),
            // JIT-27b: length receiver may be masked (array/string/
            // object root); result numeric-or-deopt, write unmasked.
            GetLengthProperty{dst,..} => (vec![], Some((reg(*dst), false))),
            // JIT-27b: receiver/object/key may all be masked; a
            // masked key deopts in the helper instead of bailing
            // compile, so a sometimes-numeric key stays native on
            // numeric calls. Write unmasked.
            GetPropertyByValue{dst,..} => (vec![], Some((reg(*dst), false))),
            // JIT-25: receiver+value may be masked; no destination.
            SetPropertyByName{..} => (vec![], None),
            // JIT-26: same for DefineOwn.
            DefineOwnPropertyByName{..} => (vec![], None),
            SetAccumulator{src} => { out.acc = st.may[reg(*src)]; (vec![], None) }
            SetRegisterFromAccumulator{dst} => (vec![], Some((reg(*dst), st.acc))),
            _ => (vec![], None),
        };
        for r in reads { if r < rc && st.may[r] { return false; } }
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
            if merged.stack.len() > STACK_SLOTS { return false; }
            if states[si].as_ref() != Some(&merged) {
                states[si] = Some(merged);
                if !in_work[si] { in_work[si] = true; work.push(si); }
            }
        }
    }
    true
}
