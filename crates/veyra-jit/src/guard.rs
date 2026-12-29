use boa_engine::jit_internals::{CodeBlock, Instruction, InstructionIterator};
use crate::compile::reg;

/// Guard dataflow may-mask; false = Bail if a masked (non-numeric
/// NaN-slot) register/argument may be read.
pub(crate) fn guard_check(cb: &CodeBlock, entry_pc: u32, mask_regs: u64, mask_args: u32, rc: usize) -> bool {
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
    let Some(&entry_idx) = idx_of.get(&(entry_pc as usize)) else { return false };
    states[entry_idx] = Some(init);
    let mut work = vec![entry_idx];
    let mut steps = 0usize;
    while let Some(i) = work.pop() {
        steps += 1;
        if steps > 1_000_000 { return false; } // dataflow bound: anti-hang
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
                if ai < 32 && (mask_args >> ai) & 1 == 1 { return false; }
                (vec![], Some((reg(*dst), false)))
            }
            PushFromRegister{src} => { if out.stack.len() >= 64 { return false; } out.stack.push(st.may[reg(*src)]); (vec![], None) }
            PopIntoRegister{dst} => { let m = out.stack.pop().unwrap_or(true); (vec![], Some((reg(*dst), m))) }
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
            if states[si].as_ref() != Some(&merged) {
                states[si] = Some(merged);
                work.push(si);
            }
        }
    }
    true
}
