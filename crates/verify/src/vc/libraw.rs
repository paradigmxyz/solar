//! Raw transient storage in library code.
//!
//! Library code runs in its caller's storage context: an internal library function is inlined,
//! and its `tload`/`tstore` act on the calling contract's transient storage, which the inlined
//! body reaches as `@host.__traw`. A library function verified on its own has no caller, so it
//! starts from an arbitrary transient storage (as every call to a contract does), which any
//! outside code it runs may change. Raw (non-transient) storage stays refused there: its slots
//! could be those of the caller's declared state or of the function's own storage parameters.
//!
//! A library function its caller summarizes by its specs (its body not run) may write the
//! caller's raw and transient storage too, and those writes were never checked against the
//! caller's layout: the summary havocs them (see `havoc_lib_summary_writes`).

use super::Vc;
use crate::{prog::Func, ty::Ty};
use solar_parse::{ast, interface::data_structures::map::FxHashSet};

/// The key of the caller's raw transient storage inside library code.
const HOST_TRAW: &str = "@host.__traw";

impl<'p, 'a> Vc<'p, 'a> {
    /// A library function verified on its own: its caller's transient storage is arbitrary when
    /// it starts.
    pub(super) fn init_lib_transient(&mut self) {
        if self.c.kind != ast::ContractKind::Library || self.host.kind != ast::ContractKind::Library
        {
            return;
        }
        // Only a library whose own assembly reaches transient storage gets the key, so the
        // obligations (and their Lean export) of every other library function stay as they were;
        // a library function without it that reaches `tload`/`tstore` through another library is
        // refused there, as before.
        let mut uses = false;
        for f in &self.c.funcs {
            for s in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
                crate::walk::all_stmts(s, &mut |s| {
                    if let ast::StmtKind::Assembly(a) = &s.kind {
                        uses |= super::yul::asm_calls_any(&a.block, &["tload", "tstore"]);
                    }
                });
            }
        }
        if !uses {
            return;
        }
        let ty = Ty::Map(Box::new(Ty::Uint(256)), Box::new(Ty::Uint(256)));
        let v = self.fresh_var("__traw", &ty);
        self.env.insert(HOST_TRAW.into(), v);
    }

    /// Outside code ran (an external call, or a `transfer`/`send` whose stipend can still reenter
    /// the caller and write transient storage) while a library function verified on its own runs:
    /// the caller's transient storage is unknown afterwards. Inside a contract (and in library code
    /// it inlines, which runs outside code in the contract's scope) there is no such key, and the
    /// contract's own havoc covers it.
    pub(super) fn havoc_lib_transient(&mut self) {
        if let Some(v) = self.env.get(HOST_TRAW).cloned() {
            let nv = self.fresh_var("__traw", &v.ty);
            self.env.insert(HOST_TRAW.into(), nv);
        }
    }

    /// A library function `f` summarized by its specs at a call: what it may write in its caller's
    /// context besides its storage parameters becomes unknown. Moving ETH changes the caller's
    /// balances. A raw `sstore` may reach any slot of the caller (its slots were never checked
    /// against the caller's layout): all of the caller's state. A raw `tstore`, or a
    /// `transfer`/`send` (whose recipient may reenter and write transient storage), may reach any
    /// transient slot: the caller's raw transient storage and every transient state variable. When
    /// `f` may call out, the caller already havocs everything.
    pub(super) fn havoc_lib_summary_writes(&mut self, f: &'p Func<'a>) {
        let Some(raw) = self.modset_raw(f, &mut FxHashSet::default()) else { return };
        let all = raw.contains("__raw");
        let transient = raw.contains("__traw") || raw.contains("__balance");
        let host = self.host;
        let keys: Vec<(String, Ty)> = self
            .env
            .iter()
            .filter_map(|(k, v)| {
                let n = k.strip_prefix("@host.")?;
                // ETH balances, and the code epoch, that its writes name (its other names are its
                // own parameters and locals)
                let own = (n == "__balance" || n == "__code_epoch") && raw.contains(n);
                let hit = n != "__time"
                    && (all
                        || own
                        || transient
                            && (n == "__traw"
                                || host
                                    .state
                                    .iter()
                                    .any(|s| s.name == n && s.transient && !s.constant)));
                hit.then(|| (k.clone(), v.ty.clone()))
            })
            .collect();
        for (k, ty) in keys {
            let v = self.fresh_var(&k[6..], &ty);
            self.env.insert(k, v);
        }
    }
}
