//! Function calls, conversions, and call-target resolution.

use super::*;
use crate::{
    link::CodeKind,
    mir::{Immediate, utils::emit_call},
};
use solar_sema::hir::Visit;
use std::ops::ControlFlow;

#[derive(Clone, Copy)]
pub(super) struct ExternalReturnPlan {
    /// The buffer of `size` bytes that static aggregate return values decode from.
    static_buffer: Option<ValueId>,
    offset: ValueId,
    size: ValueId,
    /// Whether the output area overlays the input area, as it does before Byzantium.
    overlays_input: bool,
    decode_returndata: bool,
}

/// Finds a reference to a variable of a given set in an expression.
struct ReferencesVariable<'gcx> {
    hir: &'gcx hir::Hir<'gcx>,
    variables: &'gcx [hir::VariableId],
}

impl<'gcx> Visit<'gcx> for ReferencesVariable<'gcx> {
    type BreakValue = ();

    fn hir(&self) -> &'gcx hir::Hir<'gcx> {
        self.hir
    }

    fn visit_expr(&mut self, expr: &'gcx hir::Expr<'gcx>) -> ControlFlow<()> {
        if expr.as_variable().is_some_and(|id| self.variables.contains(&id)) {
            return ControlFlow::Break(());
        }
        self.walk_expr(expr)
    }
}

/// Where an external call's input is encoded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CallInputStaging {
    /// A fresh allocation.
    Reserved,
    /// The free memory pointer, without a bump.
    Unreserved,
    /// The scratch words at address 0.
    Scratch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ExternalReturnMode {
    First,
    All,
}

impl<'gcx, 'ctx> FunctionLowerer<'gcx, 'ctx> {
    /// Returns `STATICCALL` for a `pure` or `view` function where the target has it, else `CALL`.
    pub(super) fn external_call_kind(&self, state_mutability: hir::StateMutability) -> ExtCallKind {
        if matches!(state_mutability, hir::StateMutability::Pure | hir::StateMutability::View)
            && self.cx.gcx.sess.opts.evm_version.has_static_call()
        {
            ExtCallKind::Static
        } else {
            ExtCallKind::Call
        }
    }

    /// Returns `true` if a call expecting `returns` return values must check that the callee has
    /// code.
    ///
    /// A call that expects return data needs no check from Byzantium on: a code-less callee
    /// returns nothing, so the return-data length check reverts anyway. Before Byzantium there is
    /// no `RETURNDATASIZE` and nothing subsumes the check, so every call needs it. This is solc's
    /// rule, `encodedHeadSize == 0 || !supportsReturndata()`, and it holds for every receiver:
    /// `this` is no exception, because the executing code and `address(this)` come apart under
    /// `DELEGATECALL`, where the account may well have no code of its own.
    ///
    /// With `--revert-strings debug` the check is always emitted, so a code-less target reports
    /// "Target contract does not contain code" instead of a decoding failure.
    pub(super) fn needs_code_check(&self, returns: usize) -> bool {
        let opts = &self.cx.gcx.sess.opts;
        returns == 0 || !opts.evm_version.supports_returndata() || opts.revert_strings.is_debug()
    }

    /// Returns the `gas` operand of an external call, reading the gas left, less the pre-EIP-150
    /// reserve, when [`LoweredCallOptions::gas`] left it to the call site.
    ///
    /// `may_create_account` says whether the call can create the callee's account, which a
    /// pre-EIP-150 `CALL` charges the caller for. Emit this immediately before the call: on such
    /// a target everything after the `GAS` runs on the withheld gas.
    pub(super) fn call_gas(
        &mut self,
        gas: Option<ValueId>,
        sends_value: bool,
        may_create_account: bool,
    ) -> ValueId {
        gas.unwrap_or_else(|| {
            crate::mir::utils::forwarded_call_gas(
                &mut self.builder,
                self.cx.gcx.sess.opts.evm_version,
                sends_value,
                may_create_account,
            )
        })
    }

    pub(super) fn lower_user_operator(
        &mut self,
        span: Span,
        function_id: hir::FunctionId,
        values: &[Word],
    ) -> Option<Word> {
        let function = self.cx.gcx.hir.function(function_id);
        if function.parameters.len() != values.len() || function.returns.len() != 1 {
            return self.cx.report_unsupported(span, "user-defined operator signature");
        }
        let Some(&mir_id) = self.cx.function_ids.get(&function_id) else {
            return self.cx.report_unsupported(span, "user-defined operator function");
        };
        let result_ty = self.cx.state.scalar_carrier(self.cx.gcx, function.returns[0]);
        // argument = cast operand to the operator's declared carrier type
        // result = icall operator, arguments
        let values = values
            .iter()
            .zip(function.parameters)
            .map(|(&value, &parameter)| self.bind_word(parameter, value, span))
            .collect::<Option<Vec<_>>>()?;
        let result = self.builder.icall(mir_id, values, result_ty);
        Some(self.binding_word(result, function.returns[0]))
    }

    pub(super) fn lower_call(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        callee: &'gcx hir::Expr<'gcx>,
        args: hir::CallArgs<'gcx>,
        call_opts: Option<&hir::CallOptions<'gcx>>,
        capture_value: bool,
    ) -> Option<CallResult> {
        if let Some(struct_id) = self.cx.gcx.resolved_expr(callee).and_then(|res| match res {
            hir::Res::Item(item) => item.as_struct(),
            _ => None,
        }) {
            // result = lower_struct_ctor(callee, args)
            return self.lower_struct_constructor(expr, struct_id, args).map(CallResult::Value);
        }
        if expressions::is_type_conversion(self.cx.gcx, callee) {
            // result = convert(callee, args)
            if args.len() != 1 {
                return self.cx.report_unsupported(expr.span, "type conversion");
            }
            let Some(arg) = args.exprs().next() else {
                return self.cx.report_unsupported(expr.span, "type conversion");
            };
            if let Some(hir::Res::Item(hir::ItemId::Contract(id))) = self.cx.gcx.resolved_expr(arg)
                && self.cx.gcx.hir.contract(id).kind == hir::ContractKind::Library
            {
                // address(L) => library_address(L)
                let address = self.library_contract_address(id);
                return Some(CallResult::Value(address));
            }
            let source_ty = self.cx.gcx.type_of_expr(arg.id)?;
            let target_ty = self.cx.gcx.type_of_expr(expr.id).or_else(|| {
                self.cx.gcx.resolved_expr(callee).and_then(|res| match res {
                    hir::Res::Item(
                        id @ (hir::ItemId::Contract(_)
                        | hir::ItemId::Enum(_)
                        | hir::ItemId::Udvt(_)),
                    ) => Some(self.cx.gcx.type_of_item(id)),
                    _ => None,
                })
            })?;
            if let Some(word) = self.fixed_bytes_literal(target_ty, arg) {
                return Some(CallResult::Word(self.lower_fixed_bytes_literal(arg, word)));
            }
            if target_ty.is_ref_at(DataLocation::Storage) {
                // A storage reference conversion is an identity: the result is the argument's
                // slot, so writes through it reach storage.
                // result = slot(arg)
                let access = self.require_storage_access(arg)?;
                return self.load_storage_access(expr, access).map(CallResult::Value);
            }
            if source_ty.is_ref_at(DataLocation::Storage)
                && let Some(size) = fixed_bytes_size(target_ty)
            {
                // `lower_expr` yields the slot of a storage `bytes` argument, so read the first
                // data word from it.
                // word, length = storage_bytes_first_word(slot(arg))
                // result = word & mask(min(length, width))
                let access = self.require_storage_access(arg)?;
                let (word, length) = self.storage_bytes_first_word(access.slot);
                return Some(CallResult::Value(self.bytes_prefix(word, length, size)));
            }
            let value = self.operand(arg)?.id();
            return Some(CallResult::Value(self.coerce_value(value, source_ty, target_ty)));
        }
        if let ExprKind::New(ty) = &callee.kind {
            if let TyKind::Contract(contract_id) = self.cx.gcx.type_of_hir_ty(ty).kind {
                // result = create_contract(callee, args, opts)
                return self
                    .lower_new_contract(expr, ty, contract_id, args, call_opts)
                    .map(CallResult::Value);
            }
            if args.len() != 1 {
                return self.cx.report_unsupported(expr.span, "dynamic allocation");
            }
            let Some(arg) = args.exprs().next() else {
                return self.cx.report_unsupported(expr.span, "dynamic allocation");
            };
            let uint256 = self.cx.gcx.types.uint(256);
            let len = self.lower_typed_expr(arg, uint256)?.clean(self, uint256);
            let ty = self.cx.gcx.type_of_expr(expr.id)?;
            let layout = self.types.memory_layout(ty)?;
            let size = match layout {
                MemoryObjectLayout::Bytes => self.builder.checked_padded_size(len),
                MemoryObjectLayout::DynamicArray { element_words } => {
                    let stride = self.builder.imm(u64::from(element_words));
                    let payload = self.builder.checked_mul(len, stride);
                    let one = self.builder.imm(1);
                    let words = self.builder.checked_add(payload, one);
                    let word_size = self.builder.imm(32);
                    self.builder.checked_mul(words, word_size)
                }
                _ => return self.cx.report_unsupported(expr.span, "allocation type"),
            };
            // result = alloc(size, zeroed)
            // result.length = length
            let object = self.builder.alloc(size, AllocationSemantics::SOLIDITY_ZEROED);
            self.builder.set_memory_len(object, len);
            if let TyKind::DynArray(element) = ty.peel_refs().kind
                && self.types.memory_layout(element).is_some()
            {
                // for i in 0..length { object[i] = default(element) }
                self.counted_loop(len, |this, index| {
                    let value = this.default_binding_value(element);
                    this.builder.memory_store_element(object, layout, index, value);
                    Some(())
                })?;
            }
            return Some(CallResult::Value(object));
        }
        if let Some(builtin) = self.cx.gcx.resolved_builtin(callee) {
            // result = builtin(callee, args, opts)
            return self.lower_builtin_call(expr, callee, builtin, args, call_opts, capture_value);
        }
        if let Some(TyKind::Fn(function)) = self.cx.gcx.type_of_expr(callee.id).map(|ty| ty.kind)
            && function.function_id.is_none()
        {
            if function.is_external() {
                // result = external_function_pointer_call(callee, args, opts)
                return self
                    .lower_external_function_pointer_call(callee, function, args, call_opts);
            }
            if function.is_internal() {
                // result = internal_function_pointer_call(callee, args)
                return self.lower_internal_function_pointer_call(expr, callee, function, args);
            }
        }
        if let Some(function_id) = self.cx.gcx.resolved_function(callee) {
            // result = function_call(callee, args, opts)
            return self.lower_function_call(expr, callee, function_id, args, call_opts);
        }
        if self.cx.gcx.dcx().has_errors().is_err() {
            return None;
        }
        self.cx.report_unsupported(expr.span, "function call")
    }

    pub(super) fn lower_new_contract(
        &mut self,
        _expr: &'gcx hir::Expr<'gcx>,
        ty: &hir::Type<'_>,
        contract_id: hir::ContractId,
        args: hir::CallArgs<'gcx>,
        call_opts: Option<&hir::CallOptions<'gcx>>,
    ) -> Option<ValueId> {
        let created = self.lower_create_contract(ty, contract_id, args, call_opts)?;
        self.builder.revert_returndata_unless(created);
        Some(created)
    }

    pub(super) fn lower_create_contract(
        &mut self,
        ty: &hir::Type<'_>,
        contract_id: hir::ContractId,
        args: hir::CallArgs<'gcx>,
        call_opts: Option<&hir::CallOptions<'gcx>>,
    ) -> Option<ValueId> {
        let bytecode = self.contract_code(ty.span, contract_id, CodeKind::Creation).ok()?;

        let mut call_value = self.builder.imm(U256::ZERO);
        let mut salt = None;
        if let Some(options) = call_opts {
            for option in options.args {
                match option.name.name {
                    sym::value => {
                        let uint256 = self.cx.gcx.types.uint(256);
                        call_value =
                            self.lower_typed_expr(&option.value, uint256)?.clean(self, uint256);
                    }
                    sym::salt => {
                        let bytes32 = self.cx.gcx.types.fixed_bytes(32);
                        salt = Some(
                            self.lower_typed_expr(&option.value, bytes32)?.clean(self, bytes32),
                        );
                    }
                    _ => {
                        return self.cx.report_unsupported(option.name.span, "creation option");
                    }
                }
            }
        }

        let (parameters, parameter_names) = self
            .cx
            .gcx
            .hir
            .contract(contract_id)
            .ctor
            .map(|id| {
                let constructor = self.cx.gcx.hir.function(id);
                (
                    constructor.parameters,
                    self.cx.gcx.callable_param_names(CallableParamSource::Function {
                        id,
                        skips_receiver: false,
                    }),
                )
            })
            .unwrap_or((&[], Vec::new().into()));
        if args.len() != parameters.len() {
            return self.cx.report_unsupported(args.span, "constructor argument list");
        }

        let arguments = self.lower_call_arguments(
            args,
            CallArgumentParams {
                count: parameters.len(),
                names: Some(parameter_names.as_slice()),
                reverse: false,
            },
            args.span,
            "constructor argument",
            |this, index, argument| {
                let parameter_ty = this.cx.gcx.type_of_item(parameters[index].into());
                this.lower_abi_call_argument(argument, parameter_ty)
            },
        )?;
        let (values, types) = self.resolve_abi_operands(arguments)?;
        let layout = Arc::new(AbiLayout::new(types.into_boxed_slice()));
        let static_len = (!layout.types.iter().any(AbiType::is_dynamic))
            .then(|| layout.head_size())
            .filter(|&len| EvmMemoryLayout::align_word(len).is_some());

        // len = datasize initcode(C)
        let bytecode_len_value = self.builder.data_size(bytecode, 0, false);
        // CREATE consumes a raw byte range that nothing reads afterwards, so stage it at the free
        // memory pointer without reserving it, as solc does.
        let data = self.builder.fmp();
        // datacopy initcode(C), data, len
        self.builder.data_copy(DataRef::new(bytecode, 0), data, bytecode_len_value);
        // init = creation_bytecode ++ abi_encode(constructor_args), encoded in place after the code
        let encoded = (!layout.types.is_empty()).then(|| {
            let base = self.builder.ptradd(data, bytecode_len_value);
            self.builder.abi_encode_scratch_at(layout, None, values.into_boxed_slice(), base)
        });
        let total_len = match (static_len, encoded) {
            // total_len = datasize initcode(C), len
            (Some(len), _) if len != 0 => self.builder.data_size(bytecode, len, false),
            // total_len = checked_add len, encoded_len
            (None, Some(encoded)) => {
                let encoded_len = self.builder.slice_len(encoded);
                self.builder.checked_add(bytecode_len_value, encoded_len)
            }
            _ => bytecode_len_value,
        };
        // address = create|create2(value, init, init.length[, salt])
        let created = if let Some(salt) = salt {
            self.builder.create2(call_value, data, total_len, salt)
        } else {
            self.builder.create(call_value, data, total_len)
        };
        Some(created)
    }

    pub(super) fn lower_external_function_pointer_call(
        &mut self,
        callee: &'gcx hir::Expr<'gcx>,
        function: &TyFn<'gcx>,
        args: hir::CallArgs<'gcx>,
        call_opts: Option<&hir::CallOptions<'gcx>>,
    ) -> Option<CallResult> {
        let values =
            self.lower_external_function_pointer_call_values(callee, function, args, call_opts)?;
        Some(values.into_iter().next().map_or(CallResult::Void, CallResult::Value))
    }

    pub(super) fn lower_external_function_pointer_call_values(
        &mut self,
        callee: &'gcx hir::Expr<'gcx>,
        function: &TyFn<'gcx>,
        args: hir::CallArgs<'gcx>,
        call_opts: Option<&hir::CallOptions<'gcx>>,
    ) -> Option<Vec<ValueId>> {
        let arg_exprs = self.builtin_arg_exprs(Builtin::AbiEncode, &args)?;
        if arg_exprs.len() != function.parameters.len() {
            return self.cx.report_unsupported(args.span, "external function argument list");
        }
        let function_value = self.operand(callee)?.id();
        // address, selector = split_function_pointer(function)
        let (address, selector) = self.split_external_function_pointer(function_value);

        let options = self.lower_call_options(call_opts, true, "call option")?;

        let operands = self.lower_argument_exprs(
            CallArgumentParams { count: arg_exprs.len(), names: None, reverse: false },
            arg_exprs.iter().enumerate(),
            |this, index, argument| {
                this.lower_call_input_argument(argument, function.parameters[index])
            },
        )?;
        let (values, types) = self.resolve_abi_operands(operands)?;
        let return_tys = self.external_return_types(function.returns);
        // ok = call|staticcall(address, selector, args)
        let (success, return_plan) = self.emit_external_call(
            self.external_call_kind(function.state_mutability),
            address,
            selector,
            (values, types),
            &return_tys,
            Some(options),
        );
        // if !ok { revert(0, returndatasize()) }
        self.builder.revert_returndata_unless(success);
        // results = decode_buffer | decode_returndata | load_words(ret_offset)
        self.finish_external_call(
            return_plan,
            &return_tys,
            callee.span,
            ExternalReturnMode::All,
            "codegen cannot decode external function-pointer returndata before Byzantium",
        )
    }

    pub(super) fn split_external_function_pointer(
        &mut self,
        function_value: ValueId,
    ) -> (ValueId, ValueId) {
        let selector_mask = self.builder.imm(u32::MAX);
        let selector = self.builder.and(function_value, selector_mask);
        let selector_shift = self.builder.imm(224);
        let selector = self.builder.shl(selector, selector_shift);
        let address_shift = self.builder.imm(32);
        let address = self.builder.shr(function_value, address_shift);
        (address, selector)
    }

    pub(super) fn lower_internal_function_pointer_call(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        callee: &'gcx hir::Expr<'gcx>,
        function: &TyFn<'gcx>,
        args: hir::CallArgs<'gcx>,
    ) -> Option<CallResult> {
        if args.len() != function.parameters.len() {
            return self.cx.report_unsupported(expr.span, "internal function argument list");
        }
        let function_value = self.operand(callee)?.id();
        let parameter_names = self
            .cx
            .gcx
            .call_param_source(callee)
            .map(|source| self.cx.gcx.callable_param_names(source));
        let mut values = self.lower_converted_arguments(
            args,
            CallArgumentParams {
                count: function.parameters.len(),
                names: parameter_names.as_deref(),
                reverse: false,
            },
            expr.span,
            "named internal function argument",
            |this, index, argument| this.lower_operand(argument, function.parameters[index]),
            |this, index, operand| {
                let parameter = function.parameters[index];
                let span = operand.span;
                let carried = this.convert_operand(operand)?;
                if Self::is_storage_parameter(parameter) {
                    // argument = slot of the storage argument
                    return Some(carried.raw_operand());
                }
                if !parameter.is_value_type() {
                    let value = carried.clean(this, parameter);
                    return this.materialize_call_argument(parameter, value, span);
                }
                let ty = this.cx.state.pointer_carrier(types::TypeLowerer::mir_type(parameter));
                let value = if ty == MirType::I256 {
                    carried.raw_operand()
                } else {
                    carried.clean(this, parameter)
                };
                Some(raw_scalars::cast_carrier(
                    &mut this.builder,
                    value,
                    types::TypeLowerer::value_layout(parameter),
                    ty,
                ))
            },
        )?;
        values.insert(0, function_value);

        // A pointer retyped by assembly needs its own dispatcher only when that reaches more
        // functions than the per-type one.
        let registry = &self.cx.state.pointer_registry;
        let from_assembly = registry.assembly_calls.contains(&expr.id)
            && registry
                .assembly_widens(self.cx.gcx, &InternalFunctionPointerShape::from_ty(function));
        let dispatcher = self.ensure_internal_function_pointer_dispatcher(function, from_assembly);
        if function.returns.is_empty() {
            // icall_void(dispatcher, function, args)
            self.builder.icall_void(dispatcher, values);
            return Some(CallResult::Void);
        }
        let return_types = function
            .returns
            .iter()
            .map(|&ty| self.cx.state.pointer_carrier(types::TypeLowerer::mir_type(ty)))
            .collect::<Vec<_>>();
        let result_ty = self.cx.module.intern_return_type(return_types.clone())?;
        // result = icall(dispatcher, function, args)
        let result = self.builder.icall(dispatcher, values, result_ty);
        if let [ret] = function.returns {
            self.mark_unchecked_calldata_slice(result, return_types[0]);
            return Some(CallResult::Word(self.pointer_word(result, *ret)));
        }
        Some(CallResult::Value(result))
    }

    /// Records that an internal call result of this type is a calldata slice whose range
    /// assembly may have changed, so copying it to memory checks the allocation size first.
    pub(super) fn mark_unchecked_calldata_slice(&mut self, value: ValueId, ty: MirType) {
        if ty == MirType::Slice(PtrLocation::Calldata) {
            self.unchecked_calldata_slices.insert(value);
        }
    }

    /// Returns the internal function whose pointer `expr` takes, or `None` when it takes none.
    pub(super) fn internal_function_reference(
        &self,
        expr: &'gcx hir::Expr<'gcx>,
    ) -> Option<hir::FunctionId> {
        let TyKind::Fn(function) = self.cx.gcx.type_of_expr(expr.id)?.kind else {
            return None;
        };
        if !function.is_internal() {
            return None;
        }
        let hir::Res::Item(hir::ItemId::Function(function_id)) = self.cx.gcx.resolved_expr(expr)?
        else {
            return None;
        };
        Some(self.resolve_call_target(expr, function_id))
    }

    /// Lowers a pointer to the internal function `function_id`.
    pub(super) fn lower_internal_function_value(
        &mut self,
        function_id: hir::FunctionId,
    ) -> ValueId {
        let (index, _) = self.cx.state.pointer_registry.targets.insert_full(function_id);
        self.builder.imm(internal_function_pointer_id(index))
    }

    pub(super) fn ensure_internal_function_pointer_dispatcher(
        &mut self,
        function: &TyFn<'gcx>,
        from_assembly: bool,
    ) -> FunctionId {
        // dispatch(function_ptr, params...) -> returns...
        let shape = InternalFunctionPointerShape::from_ty(function);
        let name = shape.helper_name(from_assembly);
        let InternalFunctionPointerShape { params, returns } = shape.clone();
        let id = self
            .lazy_helper(name, |this, function| {
                function.attributes.is_function_pointer_dispatcher = true;
                let mut builder = FunctionBuilder::new_semantic(function);
                builder.add_param(MirType::I256);
                for ty in params {
                    builder.add_param(ty.mir_type());
                }
                if let Some(ty) = this
                    .cx
                    .module
                    .intern_return_type(returns.into_iter().map(|ty| ty.mir_type()).collect())
                {
                    builder.set_return_type(ty);
                }
                Some(())
            })
            .expect("internal dispatcher helper construction cannot fail");
        self.cx
            .state
            .pointer_registry
            .dispatchers
            .insert(id, InternalFunctionPointerDispatch { shape, from_assembly });
        id
    }

    pub(super) fn coerce_value(&mut self, value: ValueId, from: Ty<'gcx>, to: Ty<'gcx>) -> ValueId {
        if matches!(to.peel_refs().kind, TyKind::Enum(_)) {
            self.validate_enum(to, value);
        }
        if let (Some(from_bits), Some(to_bits)) = (
            types::TypeLowerer::mir_type(from).integer_bits(),
            types::TypeLowerer::mir_type(to).integer_bits(),
        ) && fixed_bytes_size(from).is_none()
            && fixed_bytes_size(to).is_none()
        {
            let value = self.builder.cast(value, types::TypeLowerer::mir_type(from));
            return if from.is_signed() && from_bits < to_bits {
                self.builder.emit_inst(
                    InstKind::Sext(value, from_bits, to_bits),
                    Some(types::TypeLowerer::mir_type(to)),
                )
            } else {
                self.builder.cast(value, types::TypeLowerer::mir_type(to))
            };
        }
        let source_size = fixed_bytes_size(from);
        let destination_size = fixed_bytes_size(to);
        if let Some(size) = destination_size
            && (self.is_dynamic_bytes_type(from)
                || matches!(from.peel_refs().kind, TyKind::StringLiteral(..)))
        {
            let zero = self.builder.imm(0);
            let word_and_length = match self.builder.func().value_ty(value) {
                Some(
                    MirType::MEMPTR | MirType::Slice(PtrLocation::Calldata | PtrLocation::Memory),
                ) => {
                    let word = self.builder.slice_load_word(value, zero);
                    let length = self.builder.memory_len(value);
                    Some((word, length))
                }
                _ => None,
            };
            if let Some((word, length)) = word_and_length {
                return self.bytes_prefix(word, length, size);
            }
        }
        if destination_size.is_some()
            && let Some(abi_type) = self.types.abi_type(from)
        {
            // validate_calldata_bytes(value)
            self.validate_calldata_bytes_argument(value, &abi_type);
        }
        // value = fixed_bytes_to_scalar(value)
        let value = if let Some(size) = source_size
            && destination_size.is_none()
            && u64::from(32 - size.bytes()) * 8 != 0
        {
            let shift = self.builder.imm(u64::from(32 - size.bytes()) * 8);
            self.builder.shr(value, shift)
        } else {
            value
        };
        let to_mir = types::TypeLowerer::mir_type(to);
        if source_size.is_some() && destination_size.is_none() && to_mir.integer_bits().is_some() {
            return self.builder.cast(value, to_mir);
        }
        let Some(size) = destination_size else {
            return value;
        };
        let byte_value = match from.peel_refs().kind {
            TyKind::StringLiteral(..) => match self.builder.func().value_ty(value) {
                Some(MirType::MEMPTR) => Some(value),
                _ => return value,
            },
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => {
                match self.builder.func().value_ty(value) {
                    Some(MirType::MEMPTR) => Some(value),
                    Some(MirType::Slice(_)) => Some(self.materialize_memory_slice(value)),
                    _ => return value,
                }
            }
            _ => None,
        };
        if let Some(value) = byte_value {
            // value = mload(bytes.data)
            let zero = self.builder.imm(U256::ZERO);
            return self.builder.slice_load_word(value, zero);
        }
        if let Some(source_size) = source_size {
            if source_size.bytes() > size.bytes() {
                // value = clean_fixed_bytes(value, to.width)
                return self.clean_fixed_bytes(value, size.bytes());
            }
            return value;
        }
        // value = value << (32 - to.width) * 8
        let shift = self.builder.imm(u64::from(32 - size.bytes()) * 8);
        self.builder.shl(value, shift)
    }

    /// Converts the first data word of a dynamic `bytes` value of `length` bytes to a
    /// fixed-bytes value of `size`, zeroing the bytes past `min(length, size)`.
    fn bytes_prefix(&mut self, word: ValueId, length: ValueId, size: TypeSize) -> ValueId {
        // value = word & mask(min(length, fixed_width))
        let width = u64::from(size.bytes());
        let fixed_mask = self.builder.imm(U256::MAX << (256 - usize::from(size.bytes()) * 8));
        let width_value = self.builder.imm(width);
        let short = self.builder.lt(length, width_value);
        let missing = self.builder.sub(width_value, length);
        let bits_per_byte = self.builder.imm(8);
        let shift = self.builder.mul(bits_per_byte, missing);
        let short_mask = self.builder.shl(fixed_mask, shift);
        let mask = self.builder.select(short, short_mask, fixed_mask);
        self.builder.and(word, mask)
    }

    pub(super) fn decode_memory_scalar(&mut self, ty: Ty<'gcx>, value: ValueId) -> ValueId {
        if let TyKind::Fn(function) = ty.peel_refs().kind
            && function.is_external()
        {
            let shift = self.builder.imm(64);
            return self.builder.shr(value, shift);
        }
        value
    }

    // A scalar reaching a memory store is canonical unless inline assembly produced it:
    // arithmetic truncates, conversions clean, and loads from calldata, storage, and memory yield
    // clean words. Cleaning only the assembly-dirtied values keeps memory canonical without
    // masking every element copy.
    pub(super) fn encode_memory_scalar(&mut self, ty: Ty<'gcx>, value: ValueId) -> ValueId {
        if let TyKind::Fn(function) = ty.peel_refs().kind
            && function.is_external()
        {
            let shift = self.builder.imm(64);
            return self.builder.shl(value, shift);
        }
        raw_scalars::cast_carrier(
            &mut self.builder,
            value,
            types::TypeLowerer::value_layout(ty),
            MirType::I256,
        )
    }

    pub(super) fn lower_function_call(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        callee: &'gcx hir::Expr<'gcx>,
        function_id: hir::FunctionId,
        args: hir::CallArgs<'gcx>,
        call_opts: Option<&hir::CallOptions<'gcx>>,
    ) -> Option<CallResult> {
        let function = self.cx.gcx.hir.function(function_id);
        let attached = self.cx.gcx.resolved_callee(callee.id).is_some_and(|callee| callee.attached);
        let delegate_call = self.cx.gcx.type_of_expr(callee.id).is_some_and(
            |ty| matches!(ty.kind, TyKind::Fn(function) if function.is_delegate_call()),
        );
        let attached_receiver = if attached {
            let ExprKind::Member(receiver, _) = callee.kind else {
                return self.cx.report_unsupported(expr.span, "attached function receiver");
            };
            Some(receiver)
        } else {
            None
        };
        if !attached
            && let ExprKind::Member(receiver, _) = callee.kind
            && self.cx.gcx.resolved_builtin(receiver) == Some(Builtin::This)
        {
            // result = external_abi_call(this, function, args, opts)
            let function_id = self.resolve_call_target(callee, function_id);
            return self.lower_external_function_call(expr, callee, function_id, args, call_opts);
        }
        if !attached
            && let ExprKind::Member(receiver, _) = callee.kind
            && self
                .cx
                .gcx
                .type_of_expr(receiver.id)
                .is_some_and(|ty| matches!(ty.peel_refs().kind, TyKind::Contract(_)))
            && !matches!(
                function.contract.map(|id| self.cx.gcx.hir.contract(id).kind),
                Some(hir::ContractKind::Library)
            )
        {
            // result = external_abi_call(receiver, function, args, opts)
            return self.lower_external_function_call(expr, callee, function_id, args, call_opts);
        }
        let function_id = self.resolve_call_target(callee, function_id);
        let function = self.cx.gcx.hir.function(function_id);
        if delegate_call {
            // result = delegatecall(library, function, args)
            let address = self.library_address(function_id);
            return self.lower_library_call(expr, function_id, attached_receiver, args, address);
        }
        let Some(&mir_id) = self.cx.function_ids.get(&function_id) else {
            return self.lower_external_function_call(expr, callee, function_id, args, call_opts);
        };
        // call_args = materialize(receiver, args)
        let receiver_count = usize::from(attached);
        if args.len() + receiver_count != function.parameters.len() {
            return self.cx.report_unsupported(expr.span, "function argument list");
        }
        let parameter_names = self
            .cx
            .gcx
            .call_param_source(callee)
            .map(|source| self.cx.gcx.callable_param_names(source));
        let mut values = Vec::with_capacity(function.parameters.len());
        if let Some(receiver) = attached_receiver {
            let parameter_ty = self.cx.gcx.type_of_item(function.parameters[0].into());
            let value = if Self::is_storage_parameter(parameter_ty) {
                Word::from_clean(self.require_storage_access(receiver)?.slot)
            } else {
                self.lower_typed_expr(receiver, parameter_ty)?
            };
            values.push(self.bind_word(function.parameters[0], value, receiver.span)?);
        }
        let arguments = self.lower_converted_arguments(
            args,
            CallArgumentParams {
                count: function.parameters.len() - receiver_count,
                names: parameter_names.as_deref(),
                reverse: function.is_yul,
            },
            expr.span,
            "named function argument",
            |this, argument_index, argument| {
                let parameter = function.parameters[argument_index + receiver_count];
                let parameter_ty = this.cx.gcx.type_of_item(parameter.into());
                this.lower_operand(argument, parameter_ty)
            },
            |this, argument_index, operand| {
                let parameter = function.parameters[argument_index + receiver_count];
                let span = operand.span;
                let value = this.convert_operand(operand)?;
                this.bind_word(parameter, value, span)
            },
        )?;
        values.extend(arguments);
        if let Some((stmt, return_expr, struct_id, args)) =
            self.pure_struct_constructor(function_id)
        {
            return self
                .lower_pure_struct_constructor(
                    function_id,
                    &values,
                    stmt,
                    return_expr,
                    struct_id,
                    args,
                )
                .map(CallResult::Value);
        }
        if function.returns.is_empty() {
            // icall_void(function, call_args)
            self.builder.icall_void(mir_id, values);
            return Some(CallResult::Void);
        }
        let return_types = function
            .returns
            .iter()
            .map(|&ret| self.cx.state.scalar_carrier(self.cx.gcx, ret))
            .collect::<Vec<_>>();
        let result_ty = self.cx.module.intern_return_type(return_types.clone())?;
        // result = icall(function, call_args)
        let result = self.builder.icall(mir_id, values, result_ty);
        if let [ret] = function.returns {
            self.mark_unchecked_calldata_slice(result, return_types[0]);
            return Some(CallResult::Word(self.binding_word(result, *ret)));
        }
        Some(CallResult::Value(result))
    }

    /// Returns the return statement of the pure function `function_id` and the struct
    /// constructor call it returns, with the struct it builds and its arguments, when a call can
    /// inline it.
    fn pure_struct_constructor(
        &self,
        function_id: hir::FunctionId,
    ) -> Option<(&'gcx hir::Stmt<'gcx>, &'gcx hir::Expr<'gcx>, hir::StructId, hir::CallArgs<'gcx>)>
    {
        let function = self.cx.gcx.hir.function(function_id);
        if function.state_mutability != StateMutability::Pure
            || !function.modifiers.is_empty()
            || function.returns.len() != 1
        {
            return None;
        }
        let return_ty = self.cx.gcx.type_of_item(function.returns[0].into());
        if !return_ty.is_ref_at(DataLocation::Memory) {
            return None;
        }
        let TyKind::Struct(return_struct) = return_ty.peel_refs().kind else { return None };
        let body = function.body?;
        let [stmt] = body.stmts else { return None };
        let StmtKind::Return(Some(return_expr)) = stmt.kind else { return None };
        let Some((constructor, args, None)) = return_expr.peel_parens().as_call() else {
            return None;
        };
        let Some(hir::Res::Item(item)) = self.cx.gcx.resolved_expr(constructor) else {
            return None;
        };
        let struct_id = item.as_struct()?;
        if struct_id != return_struct {
            return None;
        }
        // Only the parameters are bound here, so a read of a return variable needs the call.
        // A function already being inlined is recursive and needs it too.
        if self.inlined_struct_constructors.contains(&function_id)
            || (ReferencesVariable { hir: &self.cx.gcx.hir, variables: function.returns })
                .visit_expr(return_expr)
                .is_break()
        {
            return None;
        }
        Some((stmt, return_expr, struct_id, *args))
    }

    /// Inlines the call of `function_id` with `values`, which returns the struct constructor
    /// call [`Self::pure_struct_constructor`] found.
    fn lower_pure_struct_constructor(
        &mut self,
        function_id: hir::FunctionId,
        values: &[ValueId],
        stmt: &'gcx hir::Stmt<'gcx>,
        return_expr: &'gcx hir::Expr<'gcx>,
        struct_id: hir::StructId,
        args: hir::CallArgs<'gcx>,
    ) -> Option<ValueId> {
        let function = self.cx.gcx.hir.function(function_id);
        let saved = self.snapshot_bindings(function.parameters);
        self.bind_inlined_parameters(function.parameters, values);
        self.inlined_struct_constructors.insert(function_id);
        // The callee is no part of the modifier expansion that calls it.
        let scope = std::mem::take(&mut self.coverage_scope);
        self.coverage(Site::Function(function_id));
        self.coverage(Site::Stmt(Site::key(stmt)));
        // The callee body is always checked, whatever block the call sits in.
        let unchecked = std::mem::replace(&mut self.unchecked, false);
        // Each call inlines the body again.
        let result = self.new_lowering_instance(|this| {
            this.lower_struct_constructor(return_expr, struct_id, args)
        });
        self.unchecked = unchecked;
        self.coverage_scope = scope;
        self.inlined_struct_constructors.remove(&function_id);
        self.restore_bindings(&saved);
        result
    }

    pub(super) fn lower_external_function_call(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        callee: &'gcx hir::Expr<'gcx>,
        function_id: hir::FunctionId,
        args: hir::CallArgs<'gcx>,
        call_opts: Option<&hir::CallOptions<'gcx>>,
    ) -> Option<CallResult> {
        let ExprKind::Member(receiver, _) = callee.kind else {
            return self.cx.report_unsupported(expr.span, "external function target");
        };
        let function = self.cx.gcx.hir.function(function_id);
        if args.len() != function.parameters.len() {
            return self.cx.report_unsupported(expr.span, "external function argument list");
        }
        let address = self.lower_expr(receiver)?.raw_operand();
        let options = self.lower_call_options(call_opts, true, "call option")?;
        let parameter_names = self.cx.gcx.callable_param_names(CallableParamSource::Function {
            id: function_id,
            skips_receiver: false,
        });
        let gcx = self.cx.gcx;
        let parameter_types =
            function.parameters.iter().map(move |&parameter| gcx.type_of_item(parameter.into()));
        let operands = self.lower_abi_call_arguments(
            args,
            parameter_types,
            Some(&parameter_names),
            expr.span,
            "external function argument",
            false,
        )?;
        let (values, types) = self.resolve_abi_operands(operands)?;
        let return_tys = function
            .returns
            .iter()
            .map(|&ret| self.cx.gcx.type_of_item(ret.into()))
            .collect::<Vec<_>>();
        let return_tys = self.external_return_types(&return_tys);
        let selector = self.cx.gcx.function_selector(function_id).0;
        let selector = self.builder.imm(U256::from_be_slice(&selector) << 224);
        // ok = call|staticcall(address, selector, args)
        let (success, return_plan) = self.emit_external_call(
            self.external_call_kind(function.state_mutability),
            address,
            selector,
            (values, types),
            &return_tys,
            Some(options),
        );
        // if !ok { revert(0, returndatasize()) }
        self.builder.revert_returndata_unless(success);
        // result = decode_buffer | decode_returndata | load_words(ret_offset)
        let values = self.finish_external_call(
            return_plan,
            &return_tys,
            expr.span,
            ExternalReturnMode::First,
            "codegen cannot decode external function returndata before Byzantium",
        )?;
        Some(values.into_iter().next().map_or(CallResult::Void, CallResult::Value))
    }

    pub(super) fn lower_abi_call_arguments(
        &mut self,
        args: hir::CallArgs<'gcx>,
        parameter_types: impl ExactSizeIterator<Item = Ty<'gcx>>,
        parameter_names: Option<&CallableParamNames>,
        span: Span,
        error: &'static str,
        storage_parameters: bool,
    ) -> Option<Vec<AbiOperand<'gcx>>> {
        let parameter_types = parameter_types.collect::<Vec<_>>();
        self.lower_call_arguments(
            args,
            CallArgumentParams {
                count: parameter_types.len(),
                names: parameter_names.map(CallableParamNames::as_slice),
                reverse: false,
            },
            span,
            error,
            |this, index, argument| {
                let parameter_ty = parameter_types[index];
                if storage_parameters {
                    this.lower_abi_receiver(argument, parameter_ty)
                } else {
                    this.lower_call_input_argument(argument, parameter_ty)
                }
            },
        )
    }

    fn linked_library_address(&self, contract_id: hir::ContractId) -> Option<U256> {
        let contract = self.cx.gcx.hir.contract(contract_id);
        assert_eq!(contract.kind, hir::ContractKind::Library);
        let source = self.cx.gcx.hir.source(contract.source).file.name.display().to_string();
        let libraries = &self.cx.gcx.sess.opts.libraries;
        let name = contract.name.as_str_in(self.cx.gcx.sess);
        libraries
            .iter()
            .find(|library| library.name == name && library.source.as_deref() == Some(&source))
            .or_else(|| {
                libraries.iter().find(|library| library.name == name && library.source.is_none())
            })
            .map(|library| U256::from_be_slice(library.address.as_slice()))
    }

    pub(super) fn library_address(&mut self, function_id: hir::FunctionId) -> ValueId {
        let contract_id = self
            .cx
            .gcx
            .hir
            .function(function_id)
            .contract
            .expect("library function must have a contract");
        self.library_contract_address(contract_id)
    }

    pub(super) fn library_contract_address(&mut self, contract_id: hir::ContractId) -> ValueId {
        if let Some(address) = self.linked_library_address(contract_id) {
            return self
                .builder
                .alloc_value(Value::Immediate(Immediate::for_type(Some(MirType::I160), address)));
        }
        let library =
            self.cx.module.libraries.intern(crate::link::qualified_name(self.cx.gcx, contract_id));
        // result = library_address source:library
        self.builder.library_address(library)
    }

    pub(super) fn lower_library_call(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        function_id: hir::FunctionId,
        receiver: Option<&'gcx hir::Expr<'gcx>>,
        args: hir::CallArgs<'gcx>,
        address: ValueId,
    ) -> Option<CallResult> {
        let function = self.cx.gcx.hir.function(function_id);
        let receiver_count = usize::from(receiver.is_some());
        if args.len() + receiver_count != function.parameters.len() {
            return self.cx.report_unsupported(expr.span, "library argument list");
        }
        let parameter_names = self.cx.gcx.callable_param_names(CallableParamSource::Function {
            id: function_id,
            skips_receiver: receiver.is_some(),
        });
        let gcx = self.cx.gcx;
        let parameter_types =
            function.parameters.iter().map(move |&parameter| gcx.type_of_item(parameter.into()));
        let mut parameter_types = parameter_types.skip(receiver_count);
        // receiver = lower_bound_receiver(receiver)
        let receiver = if let Some(receiver) = receiver {
            let parameter_ty = gcx.type_of_item(function.parameters[0].into());
            Some(self.lower_bound_receiver(receiver, parameter_ty)?)
        } else {
            None
        };
        let mut operands = self.lower_abi_call_arguments(
            args,
            &mut parameter_types,
            Some(&parameter_names),
            expr.span,
            "library argument",
            true,
        )?;
        if let Some(receiver) = receiver {
            operands.insert(0, receiver);
        }
        let (values, types) = self.resolve_abi_operands(operands)?;

        let return_types = function
            .returns
            .iter()
            .map(|&ret| self.cx.gcx.type_of_item(ret.into()))
            .collect::<Vec<_>>();
        let return_types = self.external_return_types(&return_types);
        let selector = self.cx.gcx.function_selector(function_id).0;
        let selector = self.builder.imm(U256::from_be_slice(&selector) << 224);
        // NOTE: Unlike every other call, this one reads `gas()` after encoding its arguments,
        // which `None` options keep.
        // ok = delegatecall(library, selector, args)
        let (success, return_plan) = self.emit_external_call(
            ExtCallKind::Delegate,
            address,
            selector,
            (values, types),
            &return_types,
            None,
        );
        // if !ok { revert(0, returndatasize()) }
        self.builder.revert_returndata_unless(success);
        if return_types.is_empty() {
            return Some(CallResult::Void);
        }
        // result = load_words(ret_offset) | abi_decode(buffer) | abi_decode(returndata)
        let values = self.finish_external_call(
            return_plan,
            &return_types,
            expr.span,
            ExternalReturnMode::First,
            "codegen cannot decode linked library returndata before Byzantium",
        )?;
        Some(values.into_iter().next().map_or(CallResult::Void, CallResult::Value))
    }

    /// Lowers the receiver of an attached library call to a value read before the arguments run,
    /// as solc copies it to memory when it evaluates the member access.
    pub(super) fn lower_bound_receiver(
        &mut self,
        receiver: &'gcx hir::Expr<'gcx>,
        parameter_ty: Ty<'gcx>,
    ) -> Option<AbiOperand<'gcx>> {
        let operand = self.lower_abi_receiver(receiver, parameter_ty)?;
        let (value, abi_type) = self.resolve_abi_operand(operand)?;
        if abi_type == AbiType::Bytes(PtrLocation::Storage) {
            // object = load_storage_bytes(slot)
            let object = self.load_storage_bytes(value);
            return Some(Step::Done((object, AbiType::Bytes(PtrLocation::Memory))));
        }
        Some(Step::Done((value, abi_type)))
    }

    pub(super) fn lower_abi_receiver(
        &mut self,
        receiver: &'gcx hir::Expr<'gcx>,
        parameter_ty: Ty<'gcx>,
    ) -> Option<AbiOperand<'gcx>> {
        if Self::is_storage_parameter(parameter_ty) {
            Some(Step::Done((self.require_storage_access(receiver)?.slot, AbiType::Word(None))))
        } else {
            self.lower_abi_call_argument(receiver, parameter_ty)
        }
    }

    fn static_aggregate_return_layout(
        &mut self,
        returns: impl Iterator<Item = Ty<'gcx>>,
    ) -> Option<AbiParamLayout> {
        let types =
            returns.map(|ty| self.types.abi_return_param_type(ty)).collect::<Option<Vec<_>>>()?;
        (!types.is_empty()
            && types.iter().all(|ty| !ty.is_dynamic())
            && types.iter().any(|ty| !ty.is_scalar_word()))
        .then(|| AbiParamLayout::new(types.into_boxed_slice()))
    }

    /// Replaces every dynamically encoded return type with a word before Byzantium.
    ///
    /// Without `RETURNDATASIZE` the size of such a value is unknowable, so solc types it as an
    /// inaccessible dynamic type whose decoding type is `uint256`
    /// (`FunctionType::returnParameterTypesWithoutDynamicTypes`): the call reserves a word for it
    /// in its output area and nothing decodes it, because the type checker rejects every use of
    /// the value. The remaining return values stay accessible.
    pub(super) fn external_return_types(&mut self, return_tys: &[Ty<'gcx>]) -> Vec<Ty<'gcx>> {
        if self.cx.gcx.sess.opts.evm_version.supports_returndata() {
            return return_tys.to_vec();
        }
        return_tys
            .iter()
            .map(|&ty| {
                if self.types.abi_return_type(ty).is_some_and(|abi| abi.is_dynamic()) {
                    self.cx.gcx.types.uint(256)
                } else {
                    ty
                }
            })
            .collect()
    }

    /// Allocates the buffer a call decodes its static aggregate returns from, with its size, which
    /// has to be in place before the input is encoded.
    ///
    /// The buffer is the one allocation a call makes that outlives it, since the decoded
    /// aggregates live in it. Taken first, it sits below the input and is disjoint from it, which
    /// lets the input be staged at the free-memory pointer without a bump: every allocation the
    /// encoding and the decoding make lands above the arguments, so one taken after them could
    /// land inside the area it is copied out of. Before Byzantium the output area overlays the
    /// arguments, so the buffer has to be separate for that reason as well.
    pub(super) fn alloc_return_buffer(
        &mut self,
        return_tys: &[Ty<'gcx>],
    ) -> Option<(ValueId, ValueId)> {
        let layout = self.static_aggregate_return_layout(return_tys.iter().copied())?;
        self.alloc_static_return_buffer(&layout)
    }

    pub(super) fn plan_return_buffer(
        &mut self,
        input: ValueId,
        zero: ValueId,
        return_tys: &[Ty<'gcx>],
        return_buffer: Option<(ValueId, ValueId)>,
    ) -> ExternalReturnPlan {
        let returns = return_tys.len();
        let decode_returndata = return_tys.iter().any(|&ty| {
            self.types.abi_return_type(ty).is_some_and(|ty| !matches!(ty, AbiType::Word(_)))
        });
        let words = (returns as u64).saturating_mul(32);
        if !self.cx.gcx.sess.opts.evm_version.supports_returndata() {
            // Before Byzantium the output area overlays the input area, as solc's
            // `appendExternalFunctionCall` lays out an ordinary call: a code-bearing callee that
            // returns fewer bytes than it declares cannot be detected without `RETURNDATASIZE`,
            // so the decoding reads the selector and arguments the call left behind rather than
            // whatever untouched memory a buffer of its own would hold.
            // offset = input
            // size = head_size(static) | returns * 32
            let size_bytes = self.pre_byzantium_output_size(return_tys, return_buffer.is_some());
            let (offset, size, size_bytes) = match size_bytes {
                Some(size_bytes) => (input, self.builder.imm(size_bytes), size_bytes),
                None => (zero, zero, 0),
            };
            return ExternalReturnPlan {
                static_buffer: return_buffer.map(|(data, _)| data).filter(|_| size_bytes != 0),
                offset,
                size,
                overlays_input: true,
                decode_returndata,
            };
        }
        // buffer ? (buffer, head_size(static))
        // decode ? (0, 0)
        // returns * 32 <= 64 ? (0, returns * 32) : (fmp, returns * 32)
        let (ret_offset, ret_size) = if let Some((data, size)) = return_buffer {
            (data, size)
        } else if decode_returndata {
            (zero, zero)
        } else if words <= 2 * EvmMemoryLayout::WORD_SIZE {
            // The scratch words.
            (zero, self.builder.imm(words))
        } else {
            // The words are loaded right after the call and nothing allocates in between, so
            // the area is free memory the call's input may share.
            (self.builder.fmp(), self.builder.imm(words))
        };
        ExternalReturnPlan {
            static_buffer: return_buffer.map(|(data, _)| data),
            offset: ret_offset,
            size: ret_size,
            overlays_input: false,
            decode_returndata,
        }
    }

    /// The size in bytes of the output area a pre-Byzantium call declares, which overlays the
    /// call's input area.
    ///
    /// This is the head size of the static return values, and nothing for a dynamically encoded
    /// one, which `finish_external_call` reports as unsupported before Byzantium.
    ///
    /// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/ReturnInfo.cpp#L43-L55>
    fn pre_byzantium_output_size(
        &mut self,
        return_tys: &[Ty<'gcx>],
        has_return_buffer: bool,
    ) -> Option<u64> {
        let static_return = self.static_aggregate_return_layout(return_tys.iter().copied());
        match &static_return {
            Some(layout) => has_return_buffer.then(|| layout.checked_head_size()).flatten(),
            None => {
                let decode_returndata = return_tys.iter().any(|&ty| {
                    self.types.abi_return_type(ty).is_some_and(|ty| !matches!(ty, AbiType::Word(_)))
                });
                (!decode_returndata).then(|| (return_tys.len() as u64).saturating_mul(32))
            }
        }
    }

    /// Touches the word above a call's output area so that the memory the call needs is already
    /// expanded when its `gas` operand is computed.
    ///
    /// A pre-EIP-150 `CALL` is charged the expansion of its input and output areas out of the gas
    /// left before the forwarded gas is checked against the remainder, and the reserve
    /// [`crate::mir::utils::forwarded_call_gas`] withholds only leaves seven gas for it. solc
    /// touches the word above the area in `appendExternalFunctionCall`, and this is the same
    /// store: the area starts at the free-memory pointer, so writing at that pointer plus the
    /// output size covers every word the call can expand memory to, whatever the arguments
    /// encode to.
    ///
    /// The store has to precede the argument encoding, which is what keeps it from clobbering an
    /// argument the call still has to send. The word it writes is above the output area, so it is
    /// either overwritten by the arguments or free memory the call leaves alone.
    ///
    /// Nothing is emitted where the gas operand is already materialized: an explicit
    /// `{gas: ...}` is the caller's business, and from EIP-150 on the forwarded gas is capped
    /// anyway, so the call cannot be aborted by an overcharge.
    pub(super) fn touch_call_output_area(
        &mut self,
        gas: Option<ValueId>,
        return_tys: &[Ty<'gcx>],
        has_return_buffer: bool,
    ) {
        if gas.is_some() || self.cx.gcx.sess.opts.evm_version.can_overcharge_gas_for_call() {
            return;
        }
        let Some(size_bytes) = self.pre_byzantium_output_size(return_tys, has_return_buffer) else {
            return;
        };
        if size_bytes == 0 {
            return;
        }
        // mstore(add(fmp(), ret_size), 0)
        let area = self.builder.fmp();
        let size = self.builder.imm(size_bytes);
        let above = self.builder.add(area, size);
        let zero = self.builder.imm(U256::ZERO);
        self.builder.store(above, zero);
    }

    /// Emits an external call of `selector` on `address` with the ABI-encoded `values`, and
    /// returns its success flag and the plan [`Self::finish_external_call`] decodes `return_tys`
    /// with. The caller handles the failure.
    ///
    /// `None` options lower the defaults, forwarding the gas left and sending no value, after
    /// the arguments are encoded rather than before them.
    pub(super) fn emit_external_call(
        &mut self,
        kind: ExtCallKind,
        address: ValueId,
        selector: ValueId,
        (values, types): (Vec<ValueId>, Vec<AbiType>),
        return_tys: &[Ty<'gcx>],
        options: Option<LoweredCallOptions>,
    ) -> (ValueId, ExternalReturnPlan) {
        // buffer = alloc head_size(static returns)
        let return_buffer = self.alloc_return_buffer(return_tys);
        // mstore(add(fmp(), ret_size), 0)
        let gas = options.and_then(|options| options.gas);
        self.touch_call_output_area(gas, return_tys, return_buffer.is_some());
        let (input, input_size) = match self.call_input_staging(&types) {
            CallInputStaging::Scratch => {
                self.encode_call_input_in_scratch(selector, &values, &types)
            }
            staging => {
                // input = abi_encode[, scratch](selector, args)
                let layout = Arc::new(AbiLayout::new(types.into_boxed_slice()));
                let values = values.into_boxed_slice();
                let encoded = if staging == CallInputStaging::Unreserved {
                    self.builder.abi_encode_scratch(layout, Some(selector), values)
                } else {
                    self.builder.abi_encode(layout, Some(selector), values)
                };
                (self.builder.slice_ptr(encoded), self.builder.slice_len(encoded))
            }
        };
        // zero = 0
        let options = options.unwrap_or_else(|| self.default_call_options());
        // ret_offset, ret_size, decode = plan_return_buffer(returns)
        let plan = self.plan_return_buffer(input, options.zero, return_tys, return_buffer);
        if self.needs_code_check(return_tys.len()) {
            self.revert_if_no_code(address);
        }
        // The code check above is emitted at every version that needs the reserve, so the call
        // cannot create the callee's account. A delegatecall transfers no value either, so its
        // reserve is the call's base cost alone.
        // gas = gas() | sub(gas(), reserve)
        let gas = self.call_gas(options.gas, options.value_set, false);
        // ok = call|staticcall|delegatecall(gas, address, [value,] input, ret_offset, ret_size)
        let policy = CallPolicy { kind, output: CallOutput::None };
        let success = emit_call(
            &mut self.builder,
            self.cx.gcx.sess.opts.evm_version,
            policy,
            address,
            Some((input, input_size)),
            Some(gas),
            Some(options.value),
            Some((plan.offset, plan.size)),
        );
        (success, plan)
    }

    /// Encodes a call input of a selector and at most one stack scalar in the scratch words,
    /// right-aligning the selector so that the input starts at address 28, and returns its
    /// address and size.
    fn encode_call_input_in_scratch(
        &mut self,
        selector: ValueId,
        values: &[ValueId],
        types: &[AbiType],
    ) -> (ValueId, ValueId) {
        // mstore(0, selector >> 224)
        let selector = match self.builder.func().value_u256(selector) {
            Some(selector) => self.builder.imm(selector >> 224),
            None => {
                let shift = self.builder.imm(224);
                self.builder.shr(selector, shift)
            }
        };
        let slot = self.builder.imm(EvmMemoryLayout::SCRATCH_SLOT);
        self.builder.store(slot, selector);
        if let (&[value], [ty]) = (values, types) {
            // mstore(32, arg)
            let value = if matches!(ty, AbiType::Function) {
                let shift = self.builder.imm(64);
                self.builder.shl(value, shift)
            } else {
                value
            };
            let address = self.builder.imm(EvmMemoryLayout::WORD_SIZE);
            self.builder.store(address, value);
        }
        // input = 28, size = 4 + 32 * args
        let input = self.builder.imm(EvmMemoryLayout::WORD_SIZE - 4);
        let size = self.builder.imm(4 + EvmMemoryLayout::WORD_SIZE * values.len() as u64);
        (input, size)
    }

    /// Where a call's input is encoded.
    ///
    /// Nothing keeps the input after the call, so from Byzantium on it needs no reservation: the
    /// callee runs in its own memory and nothing in Solidity can name the buffer. The return
    /// plan never overlays it either, since a static aggregate buffer is taken before it and the
    /// other outputs go to scratch or to unreserved memory. Before Byzantium the output area
    /// overlays the input, which stays reserved as in solc.
    ///
    /// An input of a selector and at most one stack scalar goes to the scratch words instead. The
    /// call reads its input before it writes its output, so a word returned to scratch can
    /// overlay it.
    fn call_input_staging(&self, types: &[AbiType]) -> CallInputStaging {
        if !self.cx.gcx.sess.opts.evm_version.supports_returndata() {
            CallInputStaging::Reserved
        } else if matches!(types, [] | [AbiType::Word(_) | AbiType::Function]) {
            CallInputStaging::Scratch
        } else {
            CallInputStaging::Unreserved
        }
    }

    pub(super) fn finish_external_call(
        &mut self,
        plan: ExternalReturnPlan,
        return_tys: &[Ty<'gcx>],
        span: Span,
        mode: ExternalReturnMode,
        unsupported_returndata: &'static str,
    ) -> Option<Vec<ValueId>> {
        let ExternalReturnPlan { static_buffer, offset, size, decode_returndata, .. } = plan;
        let returns = return_tys.len();
        if returns == 0 {
            return Some(Vec::new());
        }
        let source = if let Some(data) = static_buffer {
            self.revert_if_short_returndata(size);
            if plan.overlays_input {
                // The output area overlays the arguments, so the values move out of it before the
                // decoding allocates over them.
                // mcopy(data, ret_offset, ret_size)
                self.builder.copy(data, offset, size, PtrLocation::Memory);
            }
            // source = make_slice(data, size)
            Some(self.builder.make_slice(data, size, PtrLocation::Memory))
        } else if decode_returndata {
            if !self.cx.gcx.sess.opts.evm_version.supports_returndata() {
                return report_error(self.cx.gcx, span, unsupported_returndata);
            }
            Some(self.materialize_returndata_decode_source())
        } else {
            None
        };
        if let Some(source) = source {
            return if mode == ExternalReturnMode::All {
                self.lower_abi_decode_values(source, return_tys, span)
            } else {
                self.lower_decoded_return_value(source, return_tys, span).map(|value| vec![value])
            };
        }
        let values = self.decode_static_returndata(offset, return_tys);
        if mode == ExternalReturnMode::All {
            Some(values)
        } else {
            let decoded_types = return_tys
                .iter()
                .map(|&ty| types::TypeLowerer::return_encoding_ty(self.cx.gcx, ty))
                .collect::<Vec<_>>();
            Some(vec![self.pack_return_values(values, &decoded_types)])
        }
    }

    fn lower_decoded_return_value(
        &mut self,
        data: ValueId,
        return_types: &[Ty<'gcx>],
        span: Span,
    ) -> Option<ValueId> {
        // values = abi_decode(data)
        // result = insert_value(undef, field0), ...
        let values = self.lower_abi_decode_values(data, return_types, span)?;
        let decoded_types = return_types
            .iter()
            .map(|&ty| types::TypeLowerer::return_encoding_ty(self.cx.gcx, ty))
            .collect::<Vec<_>>();
        Some(self.pack_return_values(values, &decoded_types))
    }

    /// Allocates the raw buffer a call decodes its static aggregate return values from, and
    /// returns it with its size, the constant head size.
    fn alloc_static_return_buffer(
        &mut self,
        layout: &AbiParamLayout,
    ) -> Option<(ValueId, ValueId)> {
        // size = head_size(layout)
        // data = alloc size
        let size = self.builder.imm(layout.checked_head_size()?);
        let data = self.builder.alloc(size, AllocationSemantics::INTERNAL);
        Some((data, size))
    }

    fn revert_if_short_returndata(&mut self, expected: ValueId) {
        // Before Byzantium the returned length is unobservable, so there is nothing to compare
        // against; `revert_if_no_code` guards the code-less callee instead.
        if !self.cx.gcx.sess.opts.evm_version.supports_returndata() {
            return;
        }
        let actual = self.current_returndata_size();
        let short = self.builder.lt(actual, expected);
        self.builder.revert_if(short, RevertReason::TupleDataTooShort);
    }

    /// Emit after ABI encoding, whose allocation can fail even with no arguments.
    pub(super) fn revert_if_no_code(&mut self, address: ValueId) {
        // if extcodesize(address) == 0 { revert(no_code) }
        let size = self.builder.extcodesize(address);
        let missing = self.builder.eq_zero(size);
        self.builder.revert_if(missing, RevertReason::TargetContractHasNoCode);
    }

    fn decode_static_returndata(&mut self, offset: ValueId, returns: &[Ty<'gcx>]) -> Vec<ValueId> {
        // required = returns * 32
        // if returndatasize < required { revert(0, 0) }
        // for i {
        //     word = load_static_abi_return_value(offset, i, returns.len)
        //     if !valid(returns[i], word) { revert(0, 0) }
        // }
        let words = u64::try_from(returns.len()).unwrap_or(u64::MAX);
        let size = self.builder.imm(words.saturating_mul(32));
        self.revert_if_short_returndata(size);
        returns
            .iter()
            .enumerate()
            .map(|(index, &ty)| {
                let value = self.load_static_abi_return_value(offset, index, returns.len());
                self.validate_external_return_value(ty, value);
                if matches!(types::TypeLowerer::mir_type(ty), MirType::MEMPTR) {
                    self.load_static_abi_return_value_as(offset, index, returns.len(), ty)
                } else {
                    value
                }
            })
            .collect()
    }

    fn validate_external_return_value(&mut self, ty: Ty<'gcx>, value: ValueId) {
        let validator = match ty.peel_refs().kind {
            TyKind::Enum(id) => {
                Some(AbiWordValidator::EnumRange(self.cx.gcx.hir.enumm(id).variants.len() as u64))
            }
            TyKind::Fn(_) => None,
            _ => AbiWordValidator::from_return_layout(types::TypeLowerer::value_layout(ty)),
        };
        let Some(validator) = validator else { return };
        let invalid = validator.violation(&mut self.builder, value);
        self.builder.revert_if(invalid, RevertReason::Empty);
    }

    pub(super) fn resolve_call_target(
        &self,
        callee: &'gcx hir::Expr<'gcx>,
        function: hir::FunctionId,
    ) -> hir::FunctionId {
        self.cx.gcx.resolve_call_target(self.cx.contract_id, callee, function)
    }
}

fn fixed_bytes_size(ty: Ty<'_>) -> Option<TypeSize> {
    match ty.peel_refs().kind {
        TyKind::Elementary(ElementaryType::FixedBytes(size)) => Some(size),
        _ => None,
    }
}
