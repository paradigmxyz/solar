use crate::{
    hir,
    ty::{Gcx, Ty, TyAbiPrinter, TyAbiPrinterMode, TyKind, TySolcPrinter},
};
use alloy_json_abi as json;
use std::ops::ControlFlow;

impl<'gcx> Gcx<'gcx> {
    /// Returns the ABI of the given contract.
    ///
    /// Matches solc's Standard JSON `abi` output field.
    ///
    /// Reference: <https://docs.soliditylang.org/en/develop/abi-spec.html>
    pub(crate) fn build_contract_abi(self, id: hir::ContractId) -> Vec<json::AbiItem<'gcx>> {
        let mut items = Vec::new();

        let c = self.hir.contract(id);
        if let Some(ctor) = c.ctor
            && !c.is_abstract()
        {
            let json::Function { inputs, state_mutability, .. } = self.function_abi(ctor);
            items.push(json::Constructor { inputs, state_mutability }.into());
        }
        if let Some(fallback) = c.fallback {
            let json::Function { state_mutability, .. } = self.function_abi(fallback);
            items.push(json::Fallback { state_mutability }.into());
        }
        if let Some(receive) = c.receive {
            let json::Function { state_mutability, .. } = self.function_abi(receive);
            items.push(json::Receive { state_mutability }.into());
        }
        let is_library = c.kind.is_library();
        // solc inserts functions in selector order, and its sort below keeps that order for
        // overloads. Sort a copy so the interface order stays the same for other outputs.
        let mut functions = self.interface_functions(id).to_vec();
        functions.sort_unstable_by_key(|f| f.selector);
        for f in functions {
            if is_library && omitted_from_library_abi(f.ty) {
                continue;
            }
            items.push(self.function_abi_item(f.id).into());
        }
        for event in self.interface_events(id).iter() {
            items.push(self.event_abi_item(event).into());
        }
        for error in self.interface_errors(id).iter() {
            items.push(self.error_abi_item(error).into());
        }

        // https://github.com/argotorg/solidity/blob/87d86bfba64d8b88537a4a85c1d71f521986b614/libsolidity/interface/ABI.cpp#L43-L47
        fn cmp_key<'a>(item: &'a json::AbiItem<'_>) -> impl Ord + use<'a> {
            (item.json_type(), item.name())
        }
        items.sort_by(|a, b| cmp_key(a).cmp(&cmp_key(b)));

        items
    }

    pub(crate) fn function_abi(self, id: hir::FunctionId) -> json::Function {
        let f = self.hir.function(id);
        let in_library = f.contract.is_some_and(|id| self.hir.contract(id).kind.is_library());
        json::Function {
            name: f.name.unwrap_or_default().to_string(),
            inputs: f.parameters.iter().map(|&p| self.var_param_abi(p, in_library)).collect(),
            outputs: f.returns.iter().map(|&p| self.var_param_abi(p, in_library)).collect(),
            state_mutability: json_state_mutability(f.state_mutability),
        }
    }

    pub(crate) fn event_abi(self, id: hir::EventId) -> json::Event {
        let e = self.hir.event(id);
        json::Event {
            name: e.name.to_string(),
            inputs: e.parameters.iter().map(|&p| self.event_param_abi(p)).collect(),
            anonymous: e.anonymous,
        }
    }

    pub(crate) fn error_abi(self, id: hir::ErrorId) -> json::Error {
        let e = self.hir.error(id);
        json::Error {
            name: e.name.to_string(),
            inputs: e.parameters.iter().map(|&p| self.var_param_abi(p, false)).collect(),
        }
    }

    fn var_param_abi(self, id: hir::VariableId, in_library: bool) -> json::Param {
        let v = self.hir.variable(id);
        let ty = self.type_of_item(id.into());
        self.param_abi(ty, v.name.unwrap_or_default().to_string(), in_library)
    }

    fn param_abi(self, ty: Ty<'gcx>, name: String, in_library: bool) -> json::Param {
        let ty = ty.peel_refs();
        let struct_id = ty.visit(&mut |ty| match ty.kind {
            TyKind::Struct(id) => ControlFlow::Break(id),
            _ => ControlFlow::Continue(()),
        });
        json::Param {
            ty: self.print_abi_param_ty(ty, in_library),
            name,
            components: match struct_id {
                ControlFlow::Break(id) if !self.struct_recursiveness(id).is_recursive() => self
                    .item_fields(id)
                    .map(|(ty, f)| self.param_abi(ty, self.item_name(f).to_string(), in_library))
                    .collect(),
                _ => vec![],
            },
            internal_type: Some(json::InternalType::parse(&self.print_solc_param_ty(ty)).unwrap()),
        }
    }

    fn event_param_abi(self, id: hir::VariableId) -> json::EventParam {
        let json::Param { ty, name, components, internal_type } = self.var_param_abi(id, false);
        let indexed = self.hir.variable(id).indexed;
        json::EventParam { ty, name, components, internal_type, indexed }
    }

    fn print_abi_param_ty(self, ty: Ty<'gcx>, in_library: bool) -> String {
        let mut s = String::new();
        TyAbiPrinter::new(self, &mut s, TyAbiPrinterMode::Abi)
            .with_in_library(in_library)
            .print(ty)
            .unwrap();
        s
    }

    fn print_solc_param_ty(self, ty: Ty<'gcx>) -> String {
        let mut s = String::new();
        TySolcPrinter::new(self, &mut s).data_locations(false).print(ty).unwrap();
        s
    }
}

/// Returns `true` if solc leaves the given library interface function out of the JSON ABI.
///
/// solc drops two kinds of library function. One is a function whose state mutability is above
/// `view`: it can only run through `delegatecall`, so it is not callable through the ABI. The
/// other is a function that holds a parameter or a return in storage, because a storage reference
/// has no ABI encoding. Both kinds stay in the method identifiers.
///
/// Reference: <https://github.com/argotorg/solidity/blob/8a079791d9cca7a6c03fd6a8429b93aa3bddefed/libsolidity/interface/ABI.cpp#L52-L56>
fn omitted_from_library_abi(ty: Ty<'_>) -> bool {
    let TyKind::Fn(f) = ty.kind else { return false };
    !matches!(f.state_mutability, hir::StateMutability::Pure | hir::StateMutability::View)
        || f.tys().any(|ty| ty.data_stored_in(hir::DataLocation::Storage))
}

fn json_state_mutability(s: hir::StateMutability) -> json::StateMutability {
    match s {
        hir::StateMutability::Pure => json::StateMutability::Pure,
        hir::StateMutability::View => json::StateMutability::View,
        hir::StateMutability::Payable => json::StateMutability::Payable,
        hir::StateMutability::NonPayable => json::StateMutability::NonPayable,
    }
}
