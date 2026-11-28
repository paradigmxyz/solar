//! Library calls summarized by their specs.
//!
//! Library code runs in its caller's storage context: a library function its caller summarizes by
//! its specs (its body not run) may write the caller's raw and transient storage and move its ETH,
//! and those writes were never checked against the caller's layout: the summary havocs them (see
//! `havoc_lib_summary_writes`).

use super::Vc;
use crate::{prog::Func, ty::Ty};
use solar_parse::interface::data_structures::map::FxHashSet;

impl<'p, 'a> Vc<'p, 'a> {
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
