//! The certificate of `AssembleRec.checkF`, for a program with one recursive function: the
//! assembly certificate with the function's cut points as heads, and its frames: the function's
//! blocks and, for each call site's return label, the types of the words the call keeps below the
//! callee and where the caller's own return label is among them.
//!
//! A return in the function's blocks goes to every call site's label, with the words that site
//! kept below the results; a block of the function is entered only by a call, a return or a jump
//! from the same frame at the height it needs. As everywhere here, nothing is trusted: the
//! kernel's evaluation of `checkF` re-derives every claim.

use crate::{
    asm::{
        Common, Ctx, Head, InferError, Inferred, Mode, Ty, lean_tys, meet, pad, run_block, ty_le,
    },
    program::I,
};
use solar_certify_schema::stage::evm::Program;
use std::collections::{BTreeMap, BTreeSet};

/// One call site of the recursive function: its return label, the types of the words it keeps
/// below the callee and, for a call from inside the function, where its frame's return label is
/// among them.
pub type FrameCall = (usize, Vec<Ty>, Option<usize>);

/// `AssembleRec.Frames`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frames {
    /// The function's blocks.
    pub blocks: Vec<usize>,
    /// The call sites, by return label.
    pub calls: Vec<FrameCall>,
}

impl Frames {
    /// The frames as a Lean `AssembleRec.Frames` literal.
    pub fn lean(&self) -> String {
        let calls: Vec<_> = self
            .calls
            .iter()
            .map(|(t, keep, pos)| {
                let pos = pos.map_or_else(|| "none".to_string(), |p| format!("some {p}"));
                format!("({t}, {}, {pos})", lean_tys(keep))
            })
            .collect();
        let blocks: Vec<_> = self.blocks.iter().map(ToString::to_string).collect();
        format!("{{ blocks := [{}], calls := [{}] }}", blocks.join(", "), calls.join(", "))
    }
}

/// The call ending a block, `pushLabel t; jump f`, as `(t, f)` (`AssembleRec.callOf`).
fn call_of(instrs: &[I]) -> Option<(usize, usize)> {
    match instrs {
        [.., I::PushLabel(t), I::Jump(f)] => Some((*t, *f)),
        _ => None,
    }
}

/// The instructions a block of a recursive function may run besides its jumps and its call
/// (`AssembleRec.stackOnly`): stack operations and ends.
fn frame_instr(i: &I) -> bool {
    matches!(
        i,
        I::Push(_)
            | I::Dup(_)
            | I::Swap(_)
            | I::Stack(_)
            | I::Jump(_)
            | I::Jumpi(_)
            | I::JumpDyn
            | I::Stop
            | I::Ret
            | I::Revert
    )
}

fn err<T>(s: String) -> Result<T, InferError> {
    Err(InferError::Other(s))
}

/// The certificate of `AssembleRec.checkF` for a program whose one recursive function has its
/// entry at block `entry` and its cut points at `heads`, and its frames.
pub fn infer_frames(
    program: &Program,
    code: &[u8],
    heads: &BTreeMap<usize, Head>,
    entry: usize,
) -> Result<(Inferred, Frames), InferError> {
    let c = Common::new(program, code)?;
    infer_frames_in(c, heads, entry)
}

pub(crate) fn infer_frames_in(
    c: Common,
    heads: &BTreeMap<usize, Head>,
    entry: usize,
) -> Result<(Inferred, Frames), InferError> {
    let blocks = &c.blocks;
    for (b, instrs) in blocks.iter().enumerate() {
        if instrs.contains(&I::JumpiDyn) {
            return err(format!(
                "block {b} jumps to a label on the stack under a condition (jumpiDyn): the \
                 checker with frames (AssembleRec.checkF) has no conditional dynamic jump"
            ));
        }
    }
    let n = blocks.len();
    let cx: Ctx<'_> = c.ctx();
    let rets = &c.rets;
    let ends_dyn = |b: usize| blocks[b].last() == Some(&I::JumpDyn);
    let calls_entry = |b: usize| call_of(&blocks[b]).is_some_and(|(_, f)| f == entry);
    let run = |b: usize, h: i64, ty: &[Ty]| run_block(&cx, b, h, ty, Mode::default(), None).0;
    let succ = |b: usize| {
        let mut edges = run(b, 1000, &[]);
        if ends_dyn(b) {
            edges.truncate(edges.len() - rets.len());
        }
        if call_of(&blocks[b]).is_some() {
            edges.pop();
        }
        edges.into_iter().map(|e| e.target).filter(|&t| t < n).collect::<Vec<_>>()
    };
    let mut reach: BTreeSet<usize> = heads.keys().copied().collect();
    let mut todo: Vec<usize> = heads.keys().copied().collect();
    while let Some(b) = todo.pop() {
        for t in succ(b) {
            if reach.insert(t) {
                todo.push(t);
            }
        }
    }
    let mut frame: BTreeSet<usize> =
        reach.iter().copied().filter(|&b| ends_dyn(b) || calls_entry(b)).collect();
    let mut changed = true;
    while changed {
        changed = false;
        let rest: Vec<usize> = reach.difference(&frame).copied().collect();
        for b in rest {
            if succ(b).iter().any(|t| frame.contains(t)) {
                frame.insert(b);
                changed = true;
            }
        }
    }
    for &b in &frame {
        let instrs = &blocks[b];
        let body = if call_of(instrs).is_some() { &instrs[..instrs.len() - 2] } else { instrs };
        if let Some(i) = body.iter().find(|i| !frame_instr(i)) {
            return err(format!(
                "block {b} of the recursive function runs {}, outside the stack operations and \
                 jumps a block with a frame may run",
                i.py_repr()
            ));
        }
    }

    let mut ent: Vec<Option<(i64, i64, Vec<Ty>)>> = vec![None; n];
    if n > 0 {
        ent[0] = Some((0, 0, Vec::new()));
    }
    for (&t, hd) in heads {
        ent[t] = Some((hd.need, hd.high, hd.ty.clone()));
    }
    let Some(head) = heads.get(&entry) else {
        return err(format!("the recursive function's entry, block {entry}, is not a head"));
    };
    let (hneed, hty) = (head.need, &head.ty);
    let mut calls: BTreeMap<usize, (Vec<Ty>, Option<usize>)> = BTreeMap::new();
    let mut settled = false;
    for _ in 0..4 * n + 8 {
        let mut changed = false;
        // The call sites' kept words, from the types at each call.
        for b in 0..n {
            let Some((need, _, ty)) = &ent[b] else { continue };
            if !calls_entry(b) {
                continue;
            }
            let edges = run(b, *need, &pad(ty, (*need).min(ty.len() as i64)));
            let last = edges.last().expect("a call has an edge");
            let (h1, ty1) = (last.height, &last.ty);
            let t = call_of(&blocks[b]).expect("a call").0;
            if h1 < hneed || !ty_le(ty1, hty) {
                return err(format!(
                    "block {b} calls the recursive function with {h1} words typed {}, where its \
                     entry needs {hneed} typed {}",
                    lean_tys(&pad(ty1, h1.min(ty1.len() as i64))),
                    lean_tys(hty)
                ));
            }
            let keep = pad(ty1.get(hneed as usize..).unwrap_or_default(), h1 - hneed);
            let mut pos = None;
            if frame.contains(&b) {
                let labs: Vec<usize> = keep
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| **x == Some(true))
                    .map(|(j, _)| j)
                    .collect();
                if labs.len() != 1 {
                    return err(format!(
                        "the recursive call in block {b} keeps {} return labels below its \
                         callee, where its frame has one",
                        labs.len()
                    ));
                }
                pos = Some(labs[0]);
            }
            let old = calls.get(&t);
            if let Some(old) = old
                && (old.0.len() != keep.len() || old.1 != pos)
            {
                return err(format!("two calls push the return label of block {t}"));
            }
            let new = (old.map_or(keep.clone(), |o| meet(&o.0, &keep)), pos);
            if old != Some(&new) {
                calls.insert(t, new);
                changed = true;
            }
        }
        for b in 0..n {
            let Some((need, high, ty)) = ent[b].clone() else { continue };
            let mut edges = run(b, need, &pad(&ty, need.min(ty.len() as i64)));
            if calls_entry(b) {
                edges.pop();
            }
            let mut out = Vec::new();
            if ends_dyn(b) && frame.contains(&b) {
                let last = edges.last().expect("a return has edges");
                let (h_dyn, ty_dyn) = (last.height, last.ty.clone());
                edges.truncate(edges.len() - rets.len());
                for (&t, (keep, _)) in &calls {
                    let mut tty = pad(&ty_dyn, h_dyn);
                    tty.extend_from_slice(keep);
                    out.push((t, h_dyn + keep.len() as i64, high + h_dyn - need, tty));
                }
            } else if ends_dyn(b)
                && let Some(t) = rets.iter().find(|t| frame.contains(t))
            {
                return err(format!(
                    "block {b}, outside the recursive function, returns to its block {t}"
                ));
            }
            for e in edges {
                if e.target < n && frame.contains(&e.target) && !frame.contains(&b) {
                    return err(format!(
                        "block {b} enters the recursive function's block {} other than by a call",
                        e.target
                    ));
                }
                out.push((e.target, e.height, high + e.height - need, e.ty));
            }
            for (t, h, hi, tty) in out {
                if t >= n {
                    continue;
                }
                if let Some(hd) = heads.get(&t) {
                    if h < hd.need || !ty_le(&tty, &hd.ty) {
                        return err(format!(
                            "block {b} enters the recursive function's cut point at block {t} \
                             with {h} words typed {}, where it needs {} typed {}",
                            lean_tys(&pad(&tty, h.min(tty.len() as i64))),
                            hd.need,
                            lean_tys(&hd.ty)
                        ));
                    }
                    continue;
                }
                let mut new = (h, hi, tty);
                if let Some(old) = &ent[t] {
                    new = (old.0.min(new.0), old.1.max(new.1), meet(&old.2, &new.2));
                }
                if ent[t].as_ref() != Some(&new) {
                    ent[t] = Some(new);
                    changed = true;
                }
            }
        }
        if !changed {
            settled = true;
            break;
        }
    }
    if !settled {
        return err("the stack heights of the final EVM IR do not settle".to_string());
    }
    let ent: Vec<_> = ent.into_iter().map(|e| e.unwrap_or((0, 0, Vec::new()))).collect();
    let needs: Vec<i64> = ent.iter().map(|e| e.0).collect();
    let types = ent.iter().map(|e| pad(&e.2, e.0)).collect();
    let maxs: Vec<i64> = ent.iter().map(|e| e.1).collect();
    let mut inferred = c.finish(needs, types, maxs.clone(), None, false, None)?;
    for (b, (&high, &cost)) in maxs.iter().zip(&inferred.cert.costs).enumerate() {
        if high + cost as i64 > 1000 {
            return err(format!(
                "block {b}'s highest entry ({high} words) and its budget ({cost} items) exceed \
                 1000 words: the stack bound of the recursion's cut points leaves the block too \
                 little room"
            ));
        }
    }
    inferred.heads = heads.keys().copied().collect();
    let frames = Frames {
        blocks: frame.into_iter().collect(),
        calls: calls.into_iter().map(|(t, (keep, pos))| (t, keep, pos)).collect(),
    };
    Ok((inferred, frames))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        asm::Head,
        program::{blocks, layout, return_labels},
    };
    use solar_certify_schema::{
        Body, Word,
        manifest::StageManifest,
        stage::{
            Stage,
            evm::{Instr, MemoryOp, Op},
        },
    };
    use std::path::Path;

    fn fixture() -> (Program, Vec<u8>) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rec_cuts_RecSum");
        #[allow(clippy::disallowed_methods)]
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
        let m = StageManifest::read(&read("stages.json")).unwrap();
        let solar_certify_schema::stage::Program::Evm(p) =
            Stage::read(&read("Evm6.json")).unwrap().program
        else {
            panic!("an EVM IR stage")
        };
        (p, m.bytecode.hex.0)
    }

    fn heads() -> BTreeMap<usize, Head> {
        BTreeMap::from([
            (1, Head { high: 986, need: 2, ty: vec![Some(true), Some(false)] }),
            (4, Head { high: 987, need: 3, ty: vec![Some(false), Some(true), Some(false)] }),
        ])
    }

    /// `infer_frames` on a changed program, whose layout no bytecode matches: the flow analysis
    /// alone, at the example's layout.
    fn refuse(change: impl FnOnce(&mut Program)) -> String {
        let (mut p, code) = fixture();
        let real = layout(&blocks(&p), &code).unwrap();
        change(&mut p);
        let bs = blocks(&p);
        let c =
            Common { rets: return_labels(&bs), blocks: bs, layout: real, env: false, reads: false };
        infer_frames_in(c, &heads(), 1).unwrap_err().to_string()
    }

    #[test]
    fn jump_into_the_function_refuses() {
        // The dispatcher jumps into the function's base case instead of calling it.
        let e = refuse(|p| {
            let b = p
                .blocks
                .iter_mut()
                .find(|b| {
                    b.instrs.ends_with(&[Instr::PushLabel { target: 3 }, Instr::Jump { target: 1 }])
                })
                .unwrap();
            let n = b.instrs.len();
            b.instrs.splice(n - 2.., [Instr::Jump { target: 5 }]);
        });
        assert!(e.contains("enters the recursive function's block 5 other than by a call"), "{e}");
    }

    #[test]
    fn frame_block_memory_refuses() {
        // A store in the function's base case: a block with a frame runs stack operations only.
        let e = refuse(|p| {
            let push =
                Instr::Op { op: MemoryOp::Stack { op: Op::Push { value: Word::from_u64(0) } } };
            p.blocks[5].instrs.splice(1..1, [push, Instr::Op { op: MemoryOp::Store }]);
        });
        assert!(e.contains("block 5 of the recursive function runs ('store',)"), "{e}");
    }
}
