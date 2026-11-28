//! Lengths of the dynamic arrays a struct holds.
//!
//! A struct value is one SMT datatype term (`|S.n|`). An array is an SMT array plus a length
//! that the executor carries beside it (`Var::len`), so an array inside a struct would lose its
//! length on every read of the field. The datatype therefore keeps, after the fields themselves,
//! one more `Int` field per dynamic-array field: its length (`|n.f#length|`). Every term that
//! builds a struct value from its fields goes through `Vc::struct_term`, which takes each array
//! field's length from the value written there, and a field read gives the array that length
//! back (`Vc::field_var`). Where a written value's length is not tracked it is a fresh unknown,
//! as an untracked array's length always is.

use super::{Var, Vc};
use crate::ty::Ty;

/// Whether a struct field of type `ty` keeps its length in the struct's datatype.
pub(super) fn keeps_len(ty: &Ty) -> bool {
    matches!(ty, Ty::Arr(_, None))
}

/// The selector of the length the struct `sn` keeps for its dynamic-array field `f`.
pub(super) fn len_sel(sn: &str, f: &str) -> String {
    format!("|{sn}.{f}#length|")
}

/// The constructor's fields of struct `sn`'s datatype: its fields, then the length of each
/// dynamic-array field.
pub(super) fn ctor_fields(sn: &str, fs: &[(String, Ty)]) -> Vec<String> {
    let mut out: Vec<String> =
        fs.iter().map(|(f, t)| format!("(|{sn}.{f}| {})", t.sort())).collect();
    out.extend(
        fs.iter().filter(|(_, t)| keeps_len(t)).map(|(f, _)| format!("({} Int)", len_sel(sn, f))),
    );
    out
}

/// What the zero value of struct `sn` says about its lengths: every one is 0.
pub(super) fn zero_lens(sn: &str, fs: &[(String, Ty)]) -> String {
    let mut out = String::new();
    for (f, _) in fs.iter().filter(|(_, t)| keeps_len(t)) {
        out.push_str(&format!("(assert (= ({} |S.{sn}.zero|) 0))\n", len_sel(sn, f)));
    }
    out
}

impl<'p, 'a> Vc<'p, 'a> {
    /// The length of the dynamic-array field `f` of the struct value `t`. On the path that
    /// reads it, it is within `uint256`: every length stored on a path that goes on was one.
    /// The fact joins the path's guard rather than the solver's assertions, since a term such
    /// as `pop`'s `len - 1` is out of range on the paths that revert.
    pub(super) fn field_len(&mut self, sn: &str, f: &str, t: &str) -> String {
        let l = format!("({} {t})", len_sel(sn, f));
        if self.bound.is_empty() {
            self.assume(&Ty::Uint(256).range(&l).unwrap());
        }
        l
    }

    /// The field `f` (of type `fty`) of the struct value `t`, with its length when it is an
    /// array.
    pub(super) fn field_var(&mut self, sn: &str, f: &str, fty: &Ty, t: &str) -> Var {
        let len = match fty {
            Ty::Arr(_, Some(n)) => Some(n.to_string()),
            _ if keeps_len(fty) => Some(self.field_len(sn, f, t)),
            _ => None,
        };
        Var { ty: fty.clone(), t: format!("(|{sn}.{f}| {t})"), len }
    }

    /// The value of struct `sn` whose fields (`fields`, in declaration order) hold `vals`. A
    /// dynamic array keeps the length its value carries, else an unknown one.
    pub(super) fn struct_term(
        &mut self,
        sn: &str,
        fields: &[(String, Ty)],
        vals: &[Var],
    ) -> String {
        if fields.is_empty() {
            return format!("|S.{sn}.zero|");
        }
        let mut args: Vec<String> = vals.iter().map(|v| v.t.clone()).collect();
        for ((_, fty), v) in fields.iter().zip(vals) {
            if keeps_len(fty) {
                let l = match &v.len {
                    Some(l) => l.clone(),
                    None => self.arr_len(fty),
                };
                args.push(l);
            }
        }
        format!("(|mk.{sn}| {})", args.join(" "))
    }

    /// Frame candidates for a loop that writes a struct: each field (and each array field's
    /// length) of a struct the loop writes keeps its entry value. Houdini drops those the body
    /// changes, and the survivors are checked like every other candidate, so a loop that writes
    /// one field keeps what the others held.
    pub(super) fn struct_frames(
        &self,
        targets: &std::collections::BTreeSet<String>,
        entry: &super::Env,
    ) -> Vec<super::infer::Cand<'p, 'a>> {
        let mut out = vec![];
        for x in targets {
            let Some(Ty::Struct(sn)) = entry.get(x).map(|v| &v.ty) else { continue };
            let Some(fields) = self.prog.struct_fields(sn) else { continue };
            let shown = crate::hir::Names::strip_keys(x).into_owned();
            for (f, fty) in fields {
                let mut push = |sel: String, text: String| {
                    out.push(super::infer::Cand {
                        shape: super::infer::Shape::Term(format!(
                            "(= ({sel} |$v:{x}|) ({sel} |$e:{x}|))"
                        )),
                        text,
                        origin: "guard",
                    })
                };
                push(format!("|{sn}.{f}|"), format!("{shown}.{f} == entry({shown}.{f})"));
                if keeps_len(fty) {
                    push(
                        len_sel(sn, f),
                        format!("{shown}.{f}.length == entry({shown}.{f}.length)"),
                    );
                }
            }
        }
        out
    }
}
