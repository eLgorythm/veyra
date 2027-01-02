//! JIT-25 dead-alloc elimination tier-1 (Machi rancangan §5b).
//!
//! A `StoreEmptyObject` site is eligible only when the object is
//! provably never observed: identity spreads only via `Move`, no
//! alias register is ever read by anything except a `Move` source
//! or an overwrite, and no alias is live at any deopt point
//! (deopt restores every register, so a live alias would come back
//! as the undefined sentinel we store instead of allocating).
//! Truthiness/self-eq/set/get/escape all read the alias, so they
//! stay allocated. Conservative throughout: any doubt keeps the
//! alloc exactly as today.

use boa_engine::jit_internals::Instruction;
use crate::compile::reg;
use std::collections::HashSet;

/// Registers read (observable use) and written by an instruction,
/// for liveness. Accumulator is tracked as register `rc`.
fn use_def(ins: &Instruction, rc: usize) -> (Vec<usize>, Option<usize>) {
    use Instruction::*;
    match ins {
        Add{dst,lhs,rhs}|Sub{dst,lhs,rhs}|Mul{dst,lhs,rhs}|Div{dst,lhs,rhs}|Mod{dst,lhs,rhs}
        |LessThan{dst,lhs,rhs}|LessThanOrEq{dst,lhs,rhs}
        |GreaterThan{dst,lhs,rhs}|GreaterThanOrEq{dst,lhs,rhs}
        |Eq{dst,lhs,rhs}|StrictEq{dst,lhs,rhs}
        |NotEq{dst,lhs,rhs}|StrictNotEq{dst,lhs,rhs} =>
            (vec![reg(*lhs), reg(*rhs)], Some(reg(*dst))),
        Inc{dst,src}|Dec{dst,src}|Move{dst,src} => (vec![reg(*src)], Some(reg(*dst))),
        Neg{value}|Pos{value} => (vec![reg(*value)], Some(reg(*value))),
        JumpIfTrue{value,..}|JumpIfFalse{value,..} => (vec![reg(*value)], None),
        JumpIfNotLessThan{lhs,rhs,..}|JumpIfNotLessThanOrEqual{lhs,rhs,..}
        |JumpIfNotGreaterThan{lhs,rhs,..}|JumpIfNotGreaterThanOrEqual{lhs,rhs,..}
        |JumpIfNotEqual{lhs,rhs,..} => (vec![reg(*lhs), reg(*rhs)], None),
        StoreZero{dst}|StoreOne{dst}|StoreInt8{dst,..}|StoreInt16{dst,..}
        |StoreInt32{dst,..}|StoreFloat{dst,..}|StoreDouble{dst,..}
        |StoreUndefined{dst}|StoreNull{dst}|StoreNan{dst}|StoreEmptyObject{dst}
        |StoreTrue{dst}|StoreFalse{dst}|PopIntoRegister{dst}
        |SetRegisterFromAccumulator{dst} => (vec![], Some(reg(*dst))),
        GetArgument{dst,..} => (vec![], Some(reg(*dst))),
        GetPropertyByName{dst,value,..}|GetLengthProperty{dst,value,..} => (vec![reg(*value)], Some(reg(*dst))),
        // JIT-27b: index reads key+receiver+object observably.
        GetPropertyByValue{dst,key,receiver,object} =>
            (vec![reg(*key), reg(*receiver), reg(*object)], Some(reg(*dst))),
        SetPropertyByName{value,object,..} => (vec![reg(*value), reg(*object)], None),
        // JIT-26: DefineOwn reads object+value observably; an alloc
        // only DefineOwn'd is never eliminated in tier-2 (create is
        // observable via shape/keys at any deopt point).
        DefineOwnPropertyByName{object,value,..} => (vec![reg(*object), reg(*value)], None),
        PushFromRegister{src} => (vec![reg(*src)], None),
        SetAccumulator{src} => (vec![reg(*src)], Some(rc)),
        Return => (vec![rc], None),
        _ => (vec![], None),
    }
}

fn successors(instrs: &[(usize, Instruction)], idx_of: &std::collections::HashMap<usize, usize>, i: usize) -> Vec<usize> {
    use Instruction::*;
    let mut succ = Vec::new();
    let target = match &instrs[i].1 {
        Jump{address}|JumpIfTrue{address,..}|JumpIfFalse{address,..}
        |JumpIfNotLessThan{address,..}|JumpIfNotLessThanOrEqual{address,..}
        |JumpIfNotGreaterThan{address,..}|JumpIfNotGreaterThanOrEqual{address,..}
        |JumpIfNotEqual{address,..} => Some(address.as_u32() as usize),
        _ => None,
    };
    if let Some(t) = target { if let Some(&ti) = idx_of.get(&t) { succ.push(ti); } }
    if !matches!(instrs[i].1, Jump{..}|Return) && i + 1 < instrs.len() { succ.push(i + 1); }
    succ
}

/// Instructions that can deopt (restore all registers to the
/// interpreter): back-edge NaN/budget, masked compare, property
/// helper sentinel, Push/Pop sp validation, alloc overflow.
fn can_deopt(ins: &Instruction) -> bool {
    use Instruction::*;
    matches!(ins, IncrementLoopIteration
        | LessThan{..}|LessThanOrEq{..}|GreaterThan{..}|GreaterThanOrEq{..}
        | Eq{..}|NotEq{..}
        | GetPropertyByName{..}|SetPropertyByName{..}|DefineOwnPropertyByName{..}
        | GetLengthProperty{..}|GetPropertyByValue{..}
        | PushFromRegister{..}|PopIntoRegister{..}
        | StoreEmptyObject{..})
}

/// Backward liveness: live_in[i] = registers (rc = accumulator)
/// that may be read after i before being overwritten.
fn liveness(instrs: &[(usize, Instruction)], rc: usize) -> Vec<HashSet<usize>> {
    let idx_of: std::collections::HashMap<usize, usize> =
        instrs.iter().enumerate().map(|(i, (pc, _))| (*pc, i)).collect();
    let mut live_in: Vec<HashSet<usize>> = vec![HashSet::new(); instrs.len()];
    let mut live_out: Vec<HashSet<usize>> = vec![HashSet::new(); instrs.len()];
    loop {
        let mut changed = false;
        for i in (0..instrs.len()).rev() {
            let mut out: HashSet<usize> = HashSet::new();
            for si in successors(instrs, &idx_of, i) {
                out.extend(live_in[si].iter().copied());
            }
            let (uses, def) = use_def(&instrs[i].1, rc);
            let mut inn = out.clone();
            if let Some(d) = def { inn.remove(&d); }
            inn.extend(uses);
            if inn != live_in[i] || out != live_out[i] {
                live_in[i] = inn;
                live_out[i] = out;
                changed = true;
            }
        }
        if !changed { break; }
    }
    live_in
}

/// Indices (into `instrs`) of `StoreEmptyObject` sites whose alloc
/// may be eliminated. `entry_idx` is the native entry instruction.
pub fn dead_alloc_sites(
    instrs: &[(usize, Instruction)],
    entry_idx: usize,
    rc: usize,
) -> HashSet<usize> {
    use Instruction::*;
    let idx_of: std::collections::HashMap<usize, usize> =
        instrs.iter().enumerate().map(|(i, (pc, _))| (*pc, i)).collect();
    let live_in = liveness(instrs, rc);
    let mut eligible = HashSet::new();
    for (site, (_, ins)) in instrs.iter().enumerate() {
        let StoreEmptyObject{dst} = ins else { continue };
        let site_dst = reg(*dst);
        // Forward may-alias from native entry; join = union.
        // State = set of registers that may hold this site's object.
        let mut states: Vec<Option<HashSet<usize>>> = vec![None; instrs.len()];
        states[entry_idx] = Some(HashSet::new());
        let mut work = vec![entry_idx];
        let mut ok = true;
        while let Some(i) = work.pop() {
            let mut alias = states[i].clone().unwrap();
            let ins = &instrs[i].1;
            // Observable-use check (Move source is the only allowed
            // read; the site itself defines).
            if i != site {
                match ins {
                    Move{..} => {}
                    _ => {
                        let (uses, _) = use_def(ins, rc);
                        if uses.iter().any(|u| alias.contains(u)) { ok = false; }
                    }
                }
            }
            // Deopt liveness: alias live-in at a deopt point would
            // be restored as undefined. The site's own overflow
            // deopt happens before the object exists in dst, but
            // dst may still hold a previous iteration's alias.
            if can_deopt(ins) && alias.iter().any(|r| live_in[i].contains(r)) {
                ok = false;
            }
            if !ok { break; }
            // Transfer.
            match ins {
                _ if i == site => { alias.insert(site_dst); } // prev-iteration aliases in other regs stay tracked
                Move{dst, src} => {
                    if alias.contains(&reg(*src)) { alias.insert(reg(*dst)); }
                    else { alias.remove(&reg(*dst)); }
                }
                _ => {
                    let (_, def) = use_def(ins, rc);
                    if let Some(d) = def { alias.remove(&d); }
                }
            }
            for si in successors(instrs, &idx_of, i) {
                let merged = match &states[si] {
                    None => alias.clone(),
                    Some(old) => old.union(&alias).copied().collect(),
                };
                if states[si].as_ref() != Some(&merged) {
                    states[si] = Some(merged);
                    work.push(si);
                }
            }
        }
        if ok { eligible.insert(site); }
    }
    eligible
}
