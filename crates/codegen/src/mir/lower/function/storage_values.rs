//! Storage-reference access and aggregate materialization for one lowered function.

use super::*;

/// The storage an expression names, as [`FunctionLowerer::storage_place`] reads it before any of
/// the expression is lowered.
#[derive(Clone, Copy)]
pub(super) enum StoragePlace<'gcx> {
    /// A state variable or a bound storage reference.
    Variable(VariableId),
    Field {
        receiver: &'gcx hir::Expr<'gcx>,
        struct_id: hir::StructId,
        field: usize,
    },
    MappingEntry {
        receiver: &'gcx hir::Expr<'gcx>,
        index: &'gcx hir::Expr<'gcx>,
        key: Ty<'gcx>,
        value: Ty<'gcx>,
    },
    ArrayElement {
        receiver: &'gcx hir::Expr<'gcx>,
        index: &'gcx hir::Expr<'gcx>,
        element: Ty<'gcx>,
        /// The length of a fixed-size array.
        len: Option<U256>,
    },
    /// A byte of a storage `bytes` or `string`.
    Byte {
        receiver: &'gcx hir::Expr<'gcx>,
        index: &'gcx hir::Expr<'gcx>,
    },
    /// The element `push()` appends to a storage array.
    Push {
        receiver: &'gcx hir::Expr<'gcx>,
        element: Ty<'gcx>,
    },
    /// The byte `push()` appends to a storage `bytes`.
    BytePush {
        receiver: &'gcx hir::Expr<'gcx>,
    },
    /// An assignment that points the storage reference `id` at `rhs`.
    Binding {
        id: VariableId,
        rhs: &'gcx hir::Expr<'gcx>,
    },
    /// An assignment that copies `rhs` to the storage aggregate `lhs`.
    Assign {
        lhs: &'gcx hir::Expr<'gcx>,
        rhs: &'gcx hir::Expr<'gcx>,
    },
    Ternary {
        condition: &'gcx hir::Expr<'gcx>,
        then_expr: &'gcx hir::Expr<'gcx>,
        else_expr: &'gcx hir::Expr<'gcx>,
    },
    /// A call that returns a storage reference.
    Call,
}

fn build_storage_array_helper(
    function: &mut Function,
    element: crate::mir::ValueLayout,
    enum_variants: Option<u64>,
) {
    // object = load_storage_array element, slot; ret object
    let mut builder = FunctionBuilder::new_semantic(function);
    let slot = builder.add_param(MirType::I256);
    let ty = MirType::MEMPTR;
    builder.set_return_type(ty);
    let object =
        builder.emit_inst(InstKind::StorageArrayLoad { slot, element, enum_variants }, Some(ty));
    builder.ret([object]);
}

fn packed_storage_array_position(
    builder: &mut FunctionBuilder<'_>,
    index: ValueId,
    bytes: u8,
) -> (ValueId, ValueId) {
    let per_slot = u64::from(32 / bytes);
    if per_slot.is_power_of_two() {
        let slot_shift = builder.imm(u64::from(per_slot.trailing_zeros()));
        let slot_index = builder.shr(index, slot_shift);
        let slot_mask = builder.imm(per_slot - 1);
        let index_in_slot = builder.and(index, slot_mask);
        (slot_index, index_in_slot)
    } else {
        let per_slot_value = builder.imm(per_slot);
        let slot_index = builder.div(index, per_slot_value);
        let index_in_slot = builder.mod_(index, per_slot_value);
        (slot_index, index_in_slot)
    }
}

/// Builds `store_storage_bytes(slot, object)`, shared by every `bytes`/`string` store into
/// storage: one body per contract instead of one per assignment site.
///
/// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/YulUtilFunctions.cpp#L2064>
fn build_storage_bytes_store_helper(function: &mut Function) {
    // store_storage_bytes(slot, object); ret
    let mut builder = FunctionBuilder::new_semantic(function);
    let slot = builder.add_param(MirType::I256);
    let object = builder.add_param(MirType::MEMPTR);
    builder.store_storage_bytes(slot, object);
    builder.ret([]);
}

impl<'gcx, 'ctx> FunctionLowerer<'gcx, 'ctx> {
    pub(super) fn is_constant_storage_assignment(
        &self,
        lhs: &'gcx hir::Expr<'gcx>,
        rhs: &'gcx hir::Expr<'gcx>,
    ) -> bool {
        let mut root = lhs.peel_parens();
        while let ExprKind::Member(receiver, _) | ExprKind::Index(receiver, Some(_)) = &root.kind {
            root = receiver.peel_parens();
        }
        let ExprKind::Ident(_) = root.kind else { return false };
        let Some(id) = self.cx.gcx.resolved_variable(root) else { return false };
        if !self.cx.gcx.hir.variable(id).is_state_variable() {
            return false;
        }
        let Some(lhs_ty) = self.cx.gcx.type_of_expr(lhs.id) else { return false };
        let Some(rhs_ty) = self.cx.gcx.type_of_expr(rhs.id) else { return false };
        let target_ty = lhs_ty.peel_refs();
        if self.types.memory_layout(target_ty).is_none() {
            return false;
        }
        match target_ty.kind {
            TyKind::Struct(_) => {
                target_ty == rhs_ty.peel_refs()
                    && matches!(rhs.peel_parens().kind, ExprKind::Call(..))
                    && self.is_constant_storage_value(rhs, target_ty)
            }
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => {
                matches!(rhs.peel_parens().kind, ExprKind::Lit(..))
                    && self.is_constant_storage_value(rhs, target_ty)
            }
            _ => false,
        }
    }

    fn is_constant_storage_value(&self, expr: &'gcx hir::Expr<'gcx>, ty: Ty<'gcx>) -> bool {
        match ty.peel_refs().kind {
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => {
                self.constant_bytes(expr).is_some()
            }
            TyKind::Struct(struct_id) => {
                let Some((callee, args, _)) = expr.peel_parens().as_call() else {
                    return false;
                };
                let Some(hir::Res::Item(hir::ItemId::Struct(id))) =
                    self.cx.gcx.resolved_expr(callee)
                else {
                    return false;
                };
                if id != struct_id {
                    return false;
                }
                let fields = self.cx.gcx.hir.strukt(struct_id).fields;
                if args.len() != fields.len() {
                    return false;
                }
                let names =
                    self.cx.gcx.callable_param_names(CallableParamSource::Struct(struct_id));
                fields.iter().enumerate().all(|(index, &field)| {
                    args.argument_for_parameter(index, Some(names.as_slice())).is_some_and(
                        |argument| {
                            self.is_constant_storage_value(
                                argument,
                                self.cx.gcx.type_of_item(field.into()),
                            )
                        },
                    )
                })
            }
            TyKind::Array(..) | TyKind::DynArray(..) => false,
            TyKind::Elementary(_) => self.cx.gcx.const_eval().eval_expr(expr).is_ok(),
            _ => false,
        }
    }

    pub(super) fn lower_constant_storage_assignment(
        &mut self,
        lhs: &'gcx hir::Expr<'gcx>,
        rhs: &'gcx hir::Expr<'gcx>,
    ) -> Option<()> {
        let ty = self.cx.gcx.type_of_expr(lhs.id)?.peel_refs();
        // A constant that does not fold can revert, so lower the field values before the
        // storage access, in the struct constructor's order.
        let mut values = Vec::new();
        self.lower_constant_storage_fields(ty, rhs, &mut values)?;
        let access = self.require_storage_access(lhs)?;
        self.store_constant_storage_value(ty, access, rhs, &mut values.into_iter())
    }

    fn lower_constant_storage_fields(
        &mut self,
        ty: Ty<'gcx>,
        expr: &'gcx hir::Expr<'gcx>,
        values: &mut Vec<ValueId>,
    ) -> Option<()> {
        match ty.peel_refs().kind {
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => Some(()),
            TyKind::Struct(struct_id) => {
                let (_, args, _) = expr.peel_parens().as_call()?;
                let fields = self.cx.gcx.hir.strukt(struct_id).fields;
                let names =
                    self.cx.gcx.callable_param_names(CallableParamSource::Struct(struct_id));
                let fields_values = self.lower_call_arguments(
                    *args,
                    CallArgumentParams {
                        count: fields.len(),
                        names: Some(names.as_slice()),
                        reverse: false,
                    },
                    args.span,
                    "struct constructor argument",
                    |this, index, argument| {
                        let field_ty = this.cx.gcx.type_of_item(fields[index].into());
                        let mut field_values = Vec::new();
                        this.lower_constant_storage_fields(field_ty, argument, &mut field_values)?;
                        Some(field_values)
                    },
                )?;
                values.extend(fields_values.into_iter().flatten());
                Some(())
            }
            _ => {
                let expr_ty = self.cx.gcx.type_of_expr(expr.id)?;
                let constant = match self.cx.gcx.const_eval().eval_expr(expr) {
                    Ok(ConstValue::Bool(value)) => Some(self.builder.imm_bool(*value)),
                    Ok(ConstValue::Int(value)) => {
                        value.as_u256().map(|value| self.builder.imm(value))
                    }
                    _ => None,
                };
                let value = if let Some(value) = constant {
                    self.coerce_value(value, expr_ty, ty)
                } else {
                    self.lower_typed_expr(expr, ty)?.clean(self, ty)
                };
                values.push(value);
                Some(())
            }
        }
    }

    fn store_constant_storage_value(
        &mut self,
        ty: Ty<'gcx>,
        access: StorageAccess,
        expr: &'gcx hir::Expr<'gcx>,
        values: &mut std::vec::IntoIter<ValueId>,
    ) -> Option<()> {
        match ty.peel_refs().kind {
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => {
                let value = self.constant_bytes(expr)?;
                self.store_constant_storage_bytes(
                    access.slot,
                    value.as_byte_str_in(self.cx.gcx.sess),
                );
                Some(())
            }
            TyKind::Struct(struct_id) => {
                let (callee, args, _) = expr.peel_parens().as_call()?;
                let hir::Res::Item(hir::ItemId::Struct(id)) = self.cx.gcx.resolved_expr(callee)?
                else {
                    return None;
                };
                if id != struct_id {
                    return None;
                }
                let fields = self.cx.gcx.hir.strukt(struct_id).fields;
                let names =
                    self.cx.gcx.callable_param_names(CallableParamSource::Struct(struct_id));
                for (index, &field) in fields.iter().enumerate() {
                    let argument = args.argument_for_parameter(index, Some(names.as_slice()))?;
                    let field_ty = self.cx.gcx.type_of_item(field.into());
                    let location = self.cx.storage.field_location(struct_id, index)?;
                    let slot = self.builder.add_offset(access.slot, location.slot);
                    self.store_constant_storage_value(
                        field_ty,
                        StorageAccess { slot, location, offset: None },
                        argument,
                        values,
                    )?;
                }
                Some(())
            }
            _ => self.store_storage_value(ty, access, values.next()?, expr.span),
        }
    }

    /// Lowers `expr` as a storage reference, reporting an error when it names no storage.
    pub(super) fn require_storage_access(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
    ) -> Option<StorageAccess> {
        match self.storage_place(expr) {
            Some(place) => self.lower_storage_place(expr, place),
            None => self.cx.report_unsupported(expr.span, "storage access"),
        }
    }

    /// Returns the storage `expr` names, or `None` when it names none. This reads only HIR,
    /// types, and bindings, so a caller picks how to lower `expr` before it lowers any of it.
    pub(super) fn storage_place(&self, expr: &'gcx hir::Expr<'gcx>) -> Option<StoragePlace<'gcx>> {
        let gcx = self.cx.gcx;
        let is_storage_ref = |expr: &hir::Expr<'_>| {
            gcx.type_of_expr(expr.id).is_some_and(|ty| ty.is_ref_at(DataLocation::Storage))
        };
        let expr = self.peel_storage_conversions(expr);
        let variable = |id: VariableId| {
            let stored = if gcx.hir.variable(id).is_state_variable() {
                self.cx.storage.get(id).is_some()
            } else {
                self.storage_refs.contains_key(&id)
            };
            stored.then_some(StoragePlace::Variable(id))
        };
        if matches!(expr.kind, ExprKind::Member(..))
            && let Some(id) = gcx.resolved_variable(expr)
            && gcx.hir.variable(id).is_state_variable()
        {
            return variable(id);
        }
        match &expr.kind {
            ExprKind::Ident(_) => variable(gcx.resolved_variable(expr)?),
            ExprKind::Member(receiver, _) => {
                let id = gcx.resolved_variable(expr)?;
                let hir::ItemId::Struct(struct_id) = gcx.hir.variable(id).parent? else {
                    return None;
                };
                let field =
                    gcx.hir.strukt(struct_id).fields.iter().position(|&field| field == id)?;
                self.storage_place(receiver)?;
                Some(StoragePlace::Field { receiver, struct_id, field })
            }
            ExprKind::Index(receiver, Some(index)) => {
                let ty = gcx.type_of_expr(receiver.id)?;
                match ty.peel_refs().kind {
                    TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String)
                        if ty.is_ref_at(DataLocation::Storage) =>
                    {
                        Some(StoragePlace::Byte { receiver, index })
                    }
                    TyKind::Mapping(key, value) => {
                        self.storage_place(receiver)?;
                        Some(StoragePlace::MappingEntry { receiver, index, key, value })
                    }
                    TyKind::Array(element, len) => {
                        self.storage_place(receiver)?;
                        Some(StoragePlace::ArrayElement {
                            receiver,
                            index,
                            element,
                            len: Some(len),
                        })
                    }
                    TyKind::DynArray(element) => {
                        self.storage_place(receiver)?;
                        Some(StoragePlace::ArrayElement { receiver, index, element, len: None })
                    }
                    _ => None,
                }
            }
            ExprKind::Assign(lhs, None, rhs) if self.is_storage_reference_binding(lhs) => {
                let id = gcx.resolved_variable(lhs)?;
                self.storage_place(rhs)?;
                Some(StoragePlace::Binding { id, rhs })
            }
            ExprKind::Assign(lhs, None, rhs) if is_storage_ref(expr) => {
                if is_storage_ref(rhs) {
                    self.storage_place(rhs)?;
                }
                self.storage_place(lhs)?;
                Some(StoragePlace::Assign { lhs, rhs })
            }
            ExprKind::Ternary(condition, then_expr, else_expr) if is_storage_ref(expr) => {
                self.storage_place(then_expr)?;
                self.storage_place(else_expr)?;
                Some(StoragePlace::Ternary { condition, then_expr, else_expr })
            }
            ExprKind::Call(callee, arguments)
                if arguments.is_empty()
                    && gcx.resolved_builtin(callee) == Some(Builtin::ArrayPush0) =>
            {
                let ExprKind::Member(receiver, _) = &callee.kind else { return None };
                let ty = gcx.type_of_expr(receiver.id)?;
                if !ty.is_ref_at(DataLocation::Storage) {
                    return None;
                }
                match ty.peel_refs().kind {
                    TyKind::DynArray(element) => Some(StoragePlace::Push { receiver, element }),
                    TyKind::Elementary(ElementaryType::Bytes) => {
                        Some(StoragePlace::BytePush { receiver })
                    }
                    _ => None,
                }
            }
            // A call that returns a storage reference, directly or through a function pointer,
            // yields its slot.
            ExprKind::Call(callee, ..) if self.call_returns_storage_ref(callee) => {
                Some(StoragePlace::Call)
            }
            _ => None,
        }
    }

    /// Lowers `expr`, which names the storage `place` that [`Self::storage_place`] returned.
    pub(super) fn lower_storage_place(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        place: StoragePlace<'gcx>,
    ) -> Option<StorageAccess> {
        self.enter_expr(expr, |this| this.lower_storage_place_inner(expr, place))
    }

    fn lower_storage_place_inner(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        place: StoragePlace<'gcx>,
    ) -> Option<StorageAccess> {
        let expr = self.peel_storage_conversions(expr);
        match place {
            StoragePlace::Variable(id) => self.variable_storage_access(id),
            StoragePlace::Field { receiver, struct_id, field } => {
                let base = self.require_storage_access(receiver)?;
                let location = self.cx.storage.field_location(struct_id, field)?;
                let slot = self.builder.add_offset(base.slot, location.slot);
                Some(StorageAccess { slot, location, offset: None })
            }
            StoragePlace::MappingEntry { receiver, index, key, value } => {
                let base = self.require_storage_access(receiver)?;
                let index = self.lower_typed_expr(index, key)?.clean(self, key);
                let slot = self.mapping_slot(index, key, base.slot);
                if let Some((size, encoding)) = self.cx.storage.packed_encoding(value) {
                    let location = StorageLocation::exclusive_word(size, encoding);
                    return Some(StorageAccess { slot, location, offset: None });
                }
                Some(StorageAccess {
                    slot,
                    location: StorageLocation::word(U256::ZERO),
                    offset: None,
                })
            }
            StoragePlace::ArrayElement { receiver, index, element, len } => {
                let base = self.require_storage_access(receiver)?;
                // The index is checked as a raw word, like via-IR.
                // bounds_check(index, length)
                let index = self.lower_expr(index)?.raw_operand();
                let length = match len {
                    Some(len) => self.builder.imm(len),
                    None => self.builder.sload(base.slot),
                };
                if self.is_getter {
                    // if index >= length { revert(0, 0) }
                    let valid = self.builder.lt(index, length);
                    self.builder.revert_if_zero(valid, RevertReason::Empty);
                } else {
                    // bounds_check(index, length)
                    self.builder.bounds_check(index, length);
                }
                self.storage_array_element_access(base.slot, index, element, len, expr.span)
            }
            StoragePlace::Byte { receiver, index } => {
                let base = self.require_storage_access(receiver)?;
                // The index is the raw word, as in via-IR.
                let index = self.lower_expr(index)?.raw_operand();
                let index = self.builder.cast(index, MirType::I256);
                Some(self.storage_bytes_byte_access(base.slot, index))
            }
            StoragePlace::Push { receiver, element } => {
                let base = self.require_storage_access(receiver)?;
                let (access, new_length) =
                    self.storage_array_push_access(base, element, receiver.span)?;
                self.builder.sstore(base.slot, new_length);
                Some(access)
            }
            StoragePlace::BytePush { receiver } => {
                let base = self.require_storage_access(receiver)?;
                Some(self.grow_storage_bytes(base.slot))
            }
            StoragePlace::Binding { id, rhs } => {
                let access = self.require_storage_access(rhs)?;
                self.storage_refs.insert(id, access);
                Some(access)
            }
            StoragePlace::Assign { lhs, rhs } => {
                let lhs_ty = self.type_of_expr_or_variable(lhs)?;
                let rhs_ty = self.cx.gcx.type_of_expr(rhs.id)?;
                let memory_ty = rhs_ty.with_loc_if_ref(self.cx.gcx, DataLocation::Memory);
                let (access, value) = if rhs_ty.is_ref_at(DataLocation::Storage) {
                    let source = self.require_storage_access(rhs)?;
                    let access = self.require_storage_access(lhs)?;
                    // The destination expression may mutate the source's storage.
                    let value = self.load_storage_object(memory_ty, source.slot, rhs.span)?;
                    (access, value)
                } else {
                    let value = self.lower_typed_expr(rhs, memory_ty)?.clean(self, memory_ty);
                    (self.require_storage_access(lhs)?, value)
                };
                let value = self.materialize_memory_argument(memory_ty, value, rhs.span)?;
                let value = self.coerce_value(value, rhs_ty, lhs_ty);
                self.store_storage_value_with_source(lhs_ty, rhs_ty, access, value, expr.span)?;
                Some(access)
            }
            StoragePlace::Ternary { condition, then_expr, else_expr } => {
                self.storage_access_ternary(condition, then_expr, else_expr)
            }
            StoragePlace::Call => {
                let slot = self.operand(expr)?.id();
                Some(StorageAccess {
                    slot,
                    location: StorageLocation::word(U256::ZERO),
                    offset: None,
                })
            }
        }
    }

    /// Peels type conversions to storage references. Sema only allows identity conversions
    /// between storage references, so the innermost argument refers to the same storage.
    fn peel_storage_conversions<'b>(&self, expr: &'b hir::Expr<'b>) -> &'b hir::Expr<'b> {
        self.peel_type_conversions(expr, |expr, _| {
            self.cx.gcx.type_of_expr(expr.id).is_some_and(|ty| ty.is_ref_at(DataLocation::Storage))
        })
    }

    fn call_returns_storage_ref(&self, callee: &'gcx hir::Expr<'gcx>) -> bool {
        self.cx.gcx.type_of_expr(callee.id).is_some_and(|ty| {
            matches!(ty.kind, TyKind::Fn(function)
                if function.returns.first().is_some_and(|ret| ret.is_ref_at(DataLocation::Storage)))
        })
    }

    fn storage_access_ternary(
        &mut self,
        condition: &'gcx hir::Expr<'gcx>,
        then_expr: &'gcx hir::Expr<'gcx>,
        else_expr: &'gcx hir::Expr<'gcx>,
    ) -> Option<StorageAccess> {
        let condition = self.condition_operand(condition)?;
        let (then_branch, else_branch) = self.lower_branches(
            condition,
            true,
            |this| {
                this.coverage(Site::Arm(Site::expr(then_expr)));
                this.require_storage_access(then_expr)
            },
            |this| {
                this.coverage(Site::Arm(Site::expr(else_expr)));
                this.require_storage_access(else_expr)
            },
        )?;
        let mut incoming = Vec::with_capacity(2);
        if !then_branch.terminated {
            incoming.push((then_branch.block, then_branch.value));
        }
        if !else_branch.terminated {
            incoming.push((else_branch.block, else_branch.value));
        }
        self.merge_storage_accesses(incoming)
    }

    pub(super) fn is_storage_reference_binding(&self, expr: &'gcx hir::Expr<'gcx>) -> bool {
        if !matches!(expr.peel_parens().kind, ExprKind::Ident(_)) {
            return false;
        }
        self.cx
            .gcx
            .resolved_variable(expr)
            .is_some_and(|id| !self.cx.gcx.hir.variable(id).is_state_variable())
            && self
                .cx
                .gcx
                .type_of_expr(expr.id)
                .is_some_and(|ty| ty.is_ref_at(DataLocation::Storage))
    }

    fn storage_array_push_access(
        &mut self,
        base: StorageAccess,
        element: Ty<'gcx>,
        span: Span,
    ) -> Option<(StorageAccess, ValueId)> {
        // old_length = sload(array_slot)
        // if old_length >= 2**64 { panic(MemoryAllocationOverflow) }
        // new_length = add old_length, 1
        // element_slot = storage_array_element_slot(array_slot, old_length)
        //
        // A length at or above 2**64 cannot be reached by growing the array, so
        // it is a forged one, and `keccak256(array_slot) + old_length` then
        // wraps onto unrelated storage. solc's `array_push` caps it the same
        // way, before the element slot is derived. The cap also bounds the new
        // length, so the increment cannot wrap and needs no overflow check.
        let length = self.builder.sload(base.slot);
        let max_length = self.builder.imm(U256::from(u64::MAX));
        let too_long = self.builder.gt(length, max_length);
        self.builder.panic_if(too_long, PanicCode::MemoryAllocationOverflow);
        let one = self.builder.imm(1);
        let new_length = self.builder.add(length, one);
        let access = self.storage_array_element_access(base.slot, length, element, None, span)?;
        Some((access, new_length))
    }

    /// Appends one zeroed byte to a storage `bytes`/`string` value in place and
    /// returns the access for the appended element.
    ///
    /// The growth follows Solidity's short/long layout: a value that already is
    /// long only gets a new header, a value that crosses 32 bytes moves its 31
    /// data bytes into the data area, and a value that stays short keeps its
    /// data in the header. The appended byte is zeroed by the header rewrite in
    /// the short cases and by the data area already being clear in the long
    /// ones, so no extra store is needed.
    ///
    /// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/YulUtilFunctions.cpp#L1801>
    pub(super) fn grow_storage_bytes(&mut self, slot: ValueId) -> StorageAccess {
        // data = sload(slot)
        // old_length = extract_length(data)
        // new_length = old_length + 1
        // if new_length > 2**64 { panic(MemoryAllocationOverflow) }
        let (data, _, old_length) = decode_storage_bytes_header(&mut self.builder, slot);
        let one = self.builder.imm(1);
        let new_length = self.builder.add(old_length, one);
        let max_length = self.builder.imm(U256::ONE << 64);
        let too_long = self.builder.gt(new_length, max_length);
        self.builder.panic_if(too_long, PanicCode::MemoryAllocationOverflow);

        // branch old_length > 31, long, short; short: ...; long: ...
        let short_block = self.builder.create_block();
        let long_block = self.builder.create_block();
        let transition_block = self.builder.create_block();
        let packed_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        let last_byte = self.builder.imm(31);
        let is_long = self.builder.gt(old_length, last_byte);
        self.builder.branch(is_long, long_block, short_block);

        // if old_length > 31 {
        //     sstore(slot, new_length << 1 | 1)
        //     word_slot = storage_array_data_slot(slot) + old_length / 32
        // }
        self.builder.switch_to_block(long_block);
        let header = self.builder.long_storage_bytes_header(new_length);
        self.builder.sstore(slot, header);
        let long_slot = long_storage_bytes_byte_slot(&mut self.builder, slot, old_length);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(short_block);
        let at_boundary = self.builder.eq(old_length, last_byte);
        self.builder.branch(at_boundary, transition_block, packed_block);

        // if old_length == 31 {
        //     data_slot = storage_array_data_slot(slot)
        //     sstore(data_slot, data & not(0xff))
        //     sstore(slot, new_length << 1 | 1)
        // }
        self.builder.switch_to_block(transition_block);
        let data_slot = self.builder.storage_array_data_slot(slot);
        // keep_mask = !0xff
        let keep_mask = self.builder.imm(!U256::from(0xff));
        let moved = self.builder.and(data, keep_mask);
        self.builder.sstore(data_slot, moved);
        let header = self.builder.long_storage_bytes_header(new_length);
        self.builder.sstore(slot, header);
        self.builder.jump(merge_block);

        // if old_length < 31 { sstore(slot, mask(data, new_length) | new_length * 2) }
        self.builder.switch_to_block(packed_block);
        let header = self.builder.short_storage_bytes_header(data, new_length);
        self.builder.sstore(slot, header);
        self.builder.jump(merge_block);

        // word_slot = phi(long_slot, data_slot, slot)
        self.builder.switch_to_block(merge_block);
        let word_slot = self.builder.phi(vec![
            (long_block, long_slot),
            (transition_block, data_slot),
            (packed_block, slot),
        ]);
        storage_bytes_byte_access_at(&mut self.builder, word_slot, old_length)
    }

    pub(super) fn lower_storage_array_push(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        callee: &'gcx hir::Expr<'gcx>,
        argument: Option<&'gcx hir::Expr<'gcx>>,
        capture_value: bool,
    ) -> Option<CallResult> {
        let ExprKind::Member(receiver, _) = &callee.kind else {
            return self.cx.report_unsupported(expr.span, "storage array push target");
        };
        let receiver_ty = self.cx.gcx.type_of_expr(receiver.id)?.peel_refs();
        if matches!(
            receiver_ty.kind,
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String)
        ) {
            return self.lower_storage_bytes_push(receiver, argument, capture_value);
        }
        let Some((base, element)) = self.storage_array_base(receiver) else {
            return self.cx.report_unsupported(expr.span, "storage array push target");
        };
        let value = if let Some(argument) = argument {
            // Type checking rejects `push(value)` when the element type contains a (nested)
            // mapping. Bail rather than append an element whose mapping entries the copy skips
            // and which therefore keeps whatever the slots it grew into already held.
            if element.has_mapping(self.cx.gcx) {
                return self
                    .cx
                    .report_unsupported(expr.span, "storage array push of a mapping element");
            }
            let (value, source_ty) = if self.types.memory_layout(element).is_some() {
                let memory_ty = element.with_loc_if_ref(self.cx.gcx, DataLocation::Memory);
                // The copy into storage converts element-wise, so the source type has to be
                // the argument's own type: a shorter fixed array then copies only the
                // elements it has and the destination's remaining ones are zero-filled.
                let argument_ty = self.cx.gcx.type_of_expr(argument.id);
                let source_ty = argument_ty
                    .map(|ty| ty.with_loc_if_ref(self.cx.gcx, DataLocation::Memory))
                    .filter(|&ty| self.types.memory_layout(ty).is_some());
                // A storage source is loaded at its own type as well. Loading it as the
                // destination type reads the slots that follow a shorter source and decodes
                // a differently packed one at the wrong width, so the appended element ends
                // up holding unrelated state.
                let storage_source =
                    argument_ty.is_some_and(|ty| ty.is_ref_at(DataLocation::Storage));
                let load_ty = if storage_source {
                    // Unreachable today: a storage reference always has a memory layout, so
                    // the source type is always there. Kept as a fail-closed guard, because a
                    // type that ever loses one must bail rather than load at the destination
                    // type and append unrelated state.
                    let Some(source_ty) = source_ty else {
                        return self
                            .cx
                            .report_unsupported(argument.span, "storage array push source");
                    };
                    source_ty
                } else {
                    memory_ty
                };
                let source_ty = source_ty.unwrap_or(memory_ty);
                let value = self.lower_typed_expr(argument, load_ty)?.clean(self, load_ty);
                // A calldata argument is decoded at the type it is materialized with, so it
                // has to be the argument's own type as well: reading it at the destination
                // type would take the element count and the lengths from the destination.
                (self.materialize_memory_argument(source_ty, value, argument.span)?, source_ty)
            } else {
                let value = self.lower_typed_expr(argument, element)?.clean(self, element);
                // `lower_typed_expr` already applies the destination type. Re-coercing
                // fixed-bytes literals shifts their already aligned value a second time.
                (value, element)
            };
            Some((value, source_ty))
        } else {
            None
        };
        // element_slot = storage_array_element_slot(array_slot, old_length)
        // store(element_slot, argument | default)
        // sstore(array_slot, old_length + 1)
        let (element_access, new_length) =
            self.storage_array_push_access(base, element, expr.span)?;
        if let Some((value, source_ty)) = value {
            self.store_storage_value_with_source(
                element,
                source_ty,
                element_access,
                value,
                expr.span,
            )?;
        }
        self.builder.sstore(base.slot, new_length);
        // A plain `push()` writes nothing, and its value is the appended element, which keeps
        // whatever the slot already held. Aggregate elements are reached as a reference through
        // `storage_access`, so only value-typed elements are read back here, and only where the
        // value is observed: a bare `a.push();` would just read the slot it grew into.
        //
        // r = load(element_slot)
        if argument.is_none() && capture_value && self.types.memory_layout(element).is_none() {
            return self
                .load_storage_value(element, element_access, expr.span)
                .map(CallResult::Value);
        }
        Some(CallResult::Void)
    }

    /// Appends one byte to a storage `bytes`/`string` value in place.
    ///
    /// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/YulUtilFunctions.cpp#L1730>
    fn lower_storage_bytes_push(
        &mut self,
        receiver: &'gcx hir::Expr<'gcx>,
        argument: Option<&'gcx hir::Expr<'gcx>>,
        capture_value: bool,
    ) -> Option<CallResult> {
        let slot = self.require_storage_access(receiver)?.slot;
        let byte_ty = self.cx.gcx.types.fixed_bytes(1);
        let Some(argument) = argument else {
            // The zero byte a plain `push()` appends is written by the growth itself, so the
            // appended element only has to be read back to produce the call's value.
            let element = self.grow_storage_bytes(slot);
            return if capture_value {
                self.load_storage_value(byte_ty, element, receiver.span).map(CallResult::Value)
            } else {
                Some(CallResult::Void)
            };
        };
        let value = self.lower_typed_expr(argument, byte_ty)?.clean(self, byte_ty);

        // data = sload(slot)
        // old_length = extract_length(data)
        // if !(old_length < 2**64) { panic(MemoryAllocationOverflow) }
        let (data, _, old_length) = decode_storage_bytes_header(&mut self.builder, slot);
        let max_length = self.builder.imm(U256::ONE << 64);
        let in_range = self.builder.lt(old_length, max_length);
        let too_long = self.builder.eq_zero(in_range);
        self.builder.panic_if(too_long, PanicCode::MemoryAllocationOverflow);

        // Keep the short-header path first so repeated packed pushes can fall through.
        let short_block = self.builder.create_block();
        let long_block = self.builder.create_block();
        let transition_block = self.builder.create_block();
        let packed_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        let last_byte = self.builder.imm(31);
        let is_long = self.builder.gt(old_length, last_byte);
        self.builder.branch(is_long, long_block, short_block);

        // if old_length > 31 {
        //     sstore(slot, data + 2)
        //     word_slot = storage_array_data_slot(slot) + old_length / 32
        //     store_byte(word_slot, 31 - old_length % 32, value)
        // }
        self.builder.switch_to_block(long_block);
        let two = self.builder.imm(2);
        let grown = self.builder.add(data, two);
        self.builder.sstore(slot, grown);
        let word_slot = long_storage_bytes_byte_slot(&mut self.builder, slot, old_length);
        let element = storage_bytes_byte_access_at(&mut self.builder, word_slot, old_length);
        self.store_storage_value(byte_ty, element, value, receiver.span)?;
        self.builder.jump(merge_block);

        self.builder.switch_to_block(short_block);
        let at_boundary = self.builder.eq(old_length, last_byte);
        self.builder.branch(at_boundary, transition_block, packed_block);

        // if old_length == 31 {
        //     sstore(storage_array_data_slot(slot), data & not(0xff) | byte(0, value))
        //     sstore(slot, 65)
        // }
        self.builder.switch_to_block(transition_block);
        let data_slot = self.builder.storage_array_data_slot(slot);
        // keep_mask = !0xff
        let keep_mask = self.builder.imm(!U256::from(0xff));
        let moved = self.builder.and(data, keep_mask);
        let zero = self.builder.imm(0);
        let byte = self.builder.byte(zero, value);
        let word = self.builder.or(moved, byte);
        self.builder.sstore(data_slot, word);
        let header = self.builder.imm(65);
        self.builder.sstore(slot, header);
        self.builder.jump(merge_block);

        // if old_length < 31 {
        //     shift = 8 * (31 - old_length)
        //     sstore(slot, (data + 2) & not(0xff << shift) | byte(0, value) << shift)
        // }
        self.builder.switch_to_block(packed_block);
        let two = self.builder.imm(2);
        let grown = self.builder.add(data, two);
        let free_bytes = self.builder.sub(last_byte, old_length);
        let bits = self.builder.imm(8);
        let shift = self.builder.mul(free_bytes, bits);
        let byte_mask = self.builder.imm(0xff);
        let shifted_mask = self.builder.shl(byte_mask, shift);
        let keep_mask = self.builder.not(shifted_mask);
        let cleared = self.builder.and(grown, keep_mask);
        let zero = self.builder.imm(0);
        let byte = self.builder.byte(zero, value);
        let shifted = self.builder.shl(byte, shift);
        let header = self.builder.or(cleared, shifted);
        self.builder.sstore(slot, header);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(merge_block);
        Some(CallResult::Void)
    }

    pub(super) fn lower_storage_array_pop(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        callee: &'gcx hir::Expr<'gcx>,
    ) -> Option<()> {
        let ExprKind::Member(receiver, _) = &callee.kind else {
            return self.cx.report_unsupported(expr.span, "storage array pop target");
        };
        let receiver_ty = self.cx.gcx.type_of_expr(receiver.id)?.peel_refs();
        if matches!(
            receiver_ty.kind,
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String)
        ) {
            let access = self.require_storage_access(receiver)?;
            return self.lower_storage_bytes_pop(access.slot, expr.span);
        }

        let Some((base, element)) = self.storage_array_base(receiver) else {
            return self.cx.report_unsupported(expr.span, "storage array pop target");
        };

        // if length == 0 { panic(EmptyArrayPop) }
        // sstore(array_slot, length - 1)
        // clear(element[length - 1])
        let length = self.builder.sload(base.slot);
        let zero = self.builder.imm(0);
        let empty = self.builder.eq(length, zero);
        self.builder.panic_if(empty, PanicCode::EmptyArrayPop);
        let one = self.builder.imm(1);
        let last = self.builder.sub(length, one);
        self.builder.sstore(base.slot, last);
        let access =
            self.storage_array_element_access(base.slot, last, element, None, expr.span)?;
        self.clear_storage_access(element, access, expr.span)?;
        Some(())
    }

    /// Removes the last byte of a storage `bytes`/`string` value in place.
    ///
    /// A value that stays short or long only rewrites its header, plus the data
    /// word holding the removed byte when it is long; the long-to-short
    /// transition at 32 bytes moves the remaining 31 bytes back into the header
    /// and clears the data word.
    ///
    /// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/YulUtilFunctions.cpp#L1686>
    fn lower_storage_bytes_pop(&mut self, slot: ValueId, span: Span) -> Option<()> {
        // data = sload(slot)
        // old_length = extract_length(data)
        // if old_length == 0 { panic(EmptyArrayPop) }
        let (data, _, old_length) = decode_storage_bytes_header(&mut self.builder, slot);
        let zero = self.builder.imm(0);
        let empty = self.builder.eq(old_length, zero);
        self.builder.panic_if(empty, PanicCode::EmptyArrayPop);

        // Keep ordinary resizes first so packed pops fall through to their continuation.
        let resize_block = self.builder.create_block();
        let packed_block = self.builder.create_block();
        let long_block = self.builder.create_block();
        let transition_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        let word_size = self.builder.imm(32);
        let at_boundary = self.builder.eq(old_length, word_size);
        self.builder.branch(at_boundary, transition_block, resize_block);

        // if old_length == 32 {
        //     data_slot = storage_array_data_slot(slot)
        //     sstore(slot, mask(sload(data_slot), 31) | 62)
        //     sstore(data_slot, 0)
        // }
        self.builder.switch_to_block(transition_block);
        let data_slot = self.builder.storage_array_data_slot(slot);
        let word = self.builder.sload(data_slot);
        let last_byte = self.builder.imm(31);
        let header = self.builder.short_storage_bytes_header(word, last_byte);
        self.builder.sstore(slot, header);
        self.builder.sstore(data_slot, zero);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(resize_block);
        let one = self.builder.imm(1);
        let new_length = self.builder.sub(old_length, one);
        let is_short = self.builder.lt(old_length, word_size);
        self.builder.branch(is_short, packed_block, long_block);

        // if old_length < 32 { sstore(slot, mask(data, new_length) | new_length * 2) }
        self.builder.switch_to_block(packed_block);
        let header = self.builder.short_storage_bytes_header(data, new_length);
        self.builder.sstore(slot, header);
        self.builder.jump(merge_block);

        // if old_length > 32 {
        //     word_slot = storage_array_data_slot(slot) + new_length / 32
        //     store_byte(word_slot, 31 - new_length % 32, 0)
        //     sstore(slot, data - 2)
        // }
        self.builder.switch_to_block(long_block);
        let word_slot = long_storage_bytes_byte_slot(&mut self.builder, slot, new_length);
        let element = storage_bytes_byte_access_at(&mut self.builder, word_slot, new_length);
        self.clear_storage_access(self.cx.gcx.types.fixed_bytes(1), element, span)?;
        let two = self.builder.imm(2);
        let shrunk = self.builder.sub(data, two);
        self.builder.sstore(slot, shrunk);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(merge_block);
        Some(())
    }

    fn storage_array_base(
        &mut self,
        receiver: &'gcx hir::Expr<'gcx>,
    ) -> Option<(StorageAccess, Ty<'gcx>)> {
        let base = self.require_storage_access(receiver)?;
        let ty = self.cx.gcx.type_of_expr(receiver.id)?.peel_refs();
        let TyKind::DynArray(element) = ty.kind else { return None };
        Some((base, element))
    }

    fn mapping_slot(&mut self, key: ValueId, key_ty: Ty<'gcx>, slot: ValueId) -> ValueId {
        let is_dynamic = matches!(
            key_ty.peel_refs().kind,
            TyKind::Elementary(ElementaryType::String | ElementaryType::Bytes)
                | TyKind::Slice(_)
                | TyKind::StringLiteral(..)
        );
        if is_dynamic {
            return self.builder.mapping_slot_bytes(key, slot);
        }
        let key = self.encode_memory_scalar(key_ty, key);
        self.builder.mapping_slot(key, slot)
    }

    pub(super) fn storage_array_element_access(
        &mut self,
        base_slot: ValueId,
        index: ValueId,
        element: Ty<'gcx>,
        array_len: Option<U256>,
        span: Span,
    ) -> Option<StorageAccess> {
        // slot_base = dynamic ? storage_array_data_slot(base_slot) : base_slot
        let slot_base = if array_len.is_none() {
            self.builder.storage_array_data_slot(base_slot)
        } else {
            base_slot
        };
        if let Some((size, encoding)) = self.cx.storage.packed_encoding(element)
            && size.bits() < 256
        {
            let bytes = u64::from(size.bytes());
            let per_slot = U256::from(32 / bytes);
            if per_slot == U256::ONE || array_len == Some(U256::ONE) {
                // slot = slot_base + index, the element owns its slot
                let slot = self.fixed_array_element_slot(slot_base, index, U256::ONE);
                let location = StorageLocation::exclusive_word(size, encoding);
                return Some(StorageAccess { slot, location, offset: None });
            }
            // slot = slot_base + index / elements_per_slot
            // offset = (index % elements_per_slot) * element_bytes
            let location = StorageLocation::packed_word(size, encoding);
            if let Some(index) = self.builder.func().value_u256(index) {
                // slot = add slot_base, imm index / elements_per_slot
                // offset = imm index % elements_per_slot * element_bytes
                let slot = self.builder.add_offset(slot_base, index / per_slot);
                let offset = self.builder.imm(index % per_slot * U256::from(bytes));
                return Some(StorageAccess { slot, location, offset: Some(offset) });
            }
            let per_slot_value = self.builder.imm(per_slot);
            let slot_delta = self.builder.div(index, per_slot_value);
            let slot = self.builder.add(slot_base, slot_delta);
            let index_in_slot = self.builder.mod_(index, per_slot_value);
            let byte_size = self.builder.imm(bytes);
            let offset = self.builder.mul(index_in_slot, byte_size);
            return Some(StorageAccess { slot, location, offset: Some(offset) });
        }
        // slot = slot_base + index * element_slots
        let element_slots = self.cx.storage.element_slots(element, span);
        let slot = self.fixed_array_element_slot(slot_base, index, element_slots);
        Some(StorageAccess { slot, location: StorageLocation::word(U256::ZERO), offset: None })
    }

    fn fixed_array_element_slot(
        &mut self,
        base_slot: ValueId,
        index: ValueId,
        element_slots: U256,
    ) -> ValueId {
        if let Some(index) = self.builder.func().value_u256(index) {
            // slot = add base_slot, imm index * element_slots
            return self.builder.add_offset(base_slot, index.wrapping_mul(element_slots));
        }
        if element_slots == U256::ONE {
            self.builder.add(base_slot, index)
        } else {
            let stride = self.builder.imm(element_slots);
            let offset = self.builder.mul(index, stride);
            self.builder.add(base_slot, offset)
        }
    }

    pub(super) fn load_storage_access(
        &mut self,
        expr: &'gcx hir::Expr<'gcx>,
        access: StorageAccess,
    ) -> Option<ValueId> {
        let ty = self.cx.gcx.type_of_expr(expr.id)?;
        if ty.is_ref_at(DataLocation::Storage) {
            return Some(access.slot);
        }
        self.load_storage_value(ty, access, expr.span)
    }

    pub(super) fn load_storage_value(
        &mut self,
        ty: Ty<'gcx>,
        access: StorageAccess,
        span: Span,
    ) -> Option<ValueId> {
        if self.types.memory_layout(ty).is_some() {
            return self.load_storage_object(ty, access.slot, span);
        }
        let value = if let Some(offset) = access.offset {
            self.cx.storage.load_at_offset(&mut self.builder, access.location, access.slot, offset)
        } else {
            self.cx.storage.load_at(&mut self.builder, access.location, access.slot)
        };
        self.validate_enum(ty, value);
        Some(value)
    }

    pub(super) fn store_storage_value(
        &mut self,
        ty: Ty<'gcx>,
        access: StorageAccess,
        value: ValueId,
        span: Span,
    ) -> Option<()> {
        self.store_storage_value_with_source(ty, ty, access, value, span)
    }

    pub(super) fn store_storage_value_with_source(
        &mut self,
        ty: Ty<'gcx>,
        source_ty: Ty<'gcx>,
        access: StorageAccess,
        value: ValueId,
        span: Span,
    ) -> Option<()> {
        if self.types.memory_layout(ty).is_some() {
            return self.store_storage_object_with_source(ty, source_ty, access.slot, value, span);
        }
        self.validate_enum(ty, value);
        if let Some(offset) = access.offset {
            self.cx.storage.store_at_offset(
                &mut self.builder,
                access.location,
                access.slot,
                offset,
                value,
            );
        } else {
            self.cx.storage.store_at(&mut self.builder, access.location, access.slot, value);
        }
        Some(())
    }

    pub(super) fn load_storage_object(
        &mut self,
        ty: Ty<'gcx>,
        slot: ValueId,
        span: Span,
    ) -> Option<ValueId> {
        match ty.peel_refs().kind {
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => {
                // object = load_storage_bytes(slot)
                Some(self.load_storage_bytes(slot))
            }
            TyKind::Struct(struct_id) => {
                // object = alloc_struct(fields)
                // for field { object[field] = load_storage(field_slot) }
                let fields = self.cx.gcx.hir.strukt(struct_id).fields.len() as u64;
                let object = self
                    .builder
                    .alloc_word_struct(fields, AllocationSemantics::SOLIDITY_UNINITIALIZED);
                for (index, &field) in self.cx.gcx.hir.strukt(struct_id).fields.iter().enumerate() {
                    let field_ty = self.cx.gcx.type_of_item(field.into());
                    let location = self.cx.storage.field_location(struct_id, index)?;
                    let field_slot = self.builder.add_offset(slot, location.slot);
                    let value = self.load_storage_value(
                        field_ty,
                        StorageAccess { slot: field_slot, location, offset: None },
                        span,
                    )?;
                    let value = self.encode_memory_scalar(field_ty, value);
                    self.builder.memory_store_field(object, index as u64, value);
                }
                Some(object)
            }
            TyKind::Array(element, len) => {
                // object = alloc_fixed_array(len)
                // for i in 0..len { object[i] = load_storage(element_slot(i)) }
                let array_len = Some(len);
                let len = u64::try_from(len).ok()?;
                let element_words = self.types.element_words(element);
                let layout = MemoryObjectLayout::FixedArray { len, element_words };
                let size =
                    self.builder.imm(len.checked_mul(u64::from(element_words))?.saturating_mul(32));
                let object = self.builder.alloc(size, AllocationSemantics::SOLIDITY_UNINITIALIZED);
                if let Some((size, encoding)) = self.cx.storage.packed_encoding(element)
                    && 32 / size.bytes() >= 2
                    && self.types.memory_layout(element).is_none()
                {
                    self.load_packed_fixed_array(
                        object,
                        layout,
                        slot,
                        len,
                        element,
                        StorageLocation::packed_word(size, encoding),
                    )?;
                    return Some(object);
                }
                let len = self.builder.imm(len);
                self.counted_loop(len, |this, index| {
                    let access =
                        this.storage_array_element_access(slot, index, element, array_len, span)?;
                    let value = this.load_storage_value(element, access, span)?;
                    let value = this.encode_memory_scalar(element, value);
                    this.builder.memory_store_element(object, layout, index, value);
                    Some(())
                })?;
                Some(object)
            }
            TyKind::DynArray(element) => self.load_dynamic_storage_object(element, slot, span),
            _ => self.cx.report_unsupported(span, "storage object copy"),
        }
    }

    fn ensure_storage_array_helper(
        &mut self,
        element: solar_sema::ty::Ty<'gcx>,
    ) -> Option<FunctionId> {
        if matches!(
            element.peel_refs().kind,
            solar_sema::ty::TyKind::Elementary(
                solar_sema::hir::ElementaryType::Bytes | solar_sema::hir::ElementaryType::String,
            )
        ) {
            let helper = self
                .lazy_helper(sym::load_storage_bytes_array, |_, function| {
                    build_storage_array_helper(
                        function,
                        crate::mir::ValueLayout::MemoryObject(MemoryObjectKind::Bytes),
                        None,
                    );
                    Some(())
                })
                .expect("storage bytes array helper construction cannot fail");
            return Some(helper);
        }
        if let Some(name) = self.storage_struct_array_helper_name(element) {
            return self.ensure_storage_struct_array_helper(element, name);
        }
        if matches!(element.peel_refs().kind, TyKind::Fn(function) if function.is_external()) {
            return None;
        }
        if let Some((size, encoding)) = self.cx.storage.packed_encoding(element)
            && size.bits() < 256
            && self.types.memory_layout(element).is_none()
        {
            let bytes = size.bytes();
            let enum_variants = match element.peel_refs().kind {
                TyKind::Enum(id) => Some(self.cx.gcx.hir.enumm(id).variants.len() as u64),
                _ => None,
            };
            let name = match enum_variants {
                Some(variants) => helper_name(
                    sym::load_storage_packed_array,
                    format!("{bytes}_{}_enum_{variants}", encoding as u8),
                ),
                None => helper_name(
                    sym::load_storage_packed_array,
                    format!("{bytes}_{}", encoding as u8),
                ),
            };
            let helper = self
                .lazy_helper(name, |_, function| {
                    build_storage_array_helper(
                        function,
                        match encoding {
                            StorageEncoding::Unsigned => crate::mir::ValueLayout::UInt(size),
                            StorageEncoding::Signed => crate::mir::ValueLayout::Int(size),
                            StorageEncoding::FixedBytes => {
                                crate::mir::ValueLayout::FixedBytes(size)
                            }
                        },
                        enum_variants,
                    );
                    Some(())
                })
                .expect("packed storage array helper construction cannot fail");
            return Some(helper);
        }
        if self.types.element_words(element) == 1
            && self.types.memory_layout(element).is_none()
            && self.cx.storage.packed_encoding(element).is_none_or(|(size, _)| size.bits() == 256)
        {
            let helper = self
                .lazy_helper(sym::load_storage_word_array, |_, function| {
                    build_storage_array_helper(function, crate::mir::ValueLayout::uint256(), None);
                    Some(())
                })
                .expect("storage word array helper construction cannot fail");
            return Some(helper);
        }
        None
    }

    fn ensure_storage_struct_array_helper(
        &mut self,
        element: solar_sema::ty::Ty<'gcx>,
        name: Symbol,
    ) -> Option<FunctionId> {
        self.lazy_helper(name, |this, function| {
            let mut lowerer = FunctionLowerer::new(this.cx.reborrow(), function);
            lowerer.lower_storage_struct_array_helper(element)
        })
    }

    /// Names the helper for a dynamic array of structs, or of fixed arrays of a recursive struct
    /// such as `Node[2][]` in `struct Node { Node[2][] pairs; }`. Inlining the latter would recurse
    /// through `Node` forever, so its helper cuts the cycle like the one for `Node[]`.
    fn storage_struct_array_helper_name(&self, element: Ty<'gcx>) -> Option<Symbol> {
        let mut lens = String::new();
        let mut ty = element.peel_refs();
        while let TyKind::Array(inner, len) = ty.kind {
            lens.push_str(&format!("_{len}"));
            ty = inner.peel_refs();
        }
        let TyKind::Struct(struct_id) = ty.kind else { return None };
        if !lens.is_empty() && !self.storage_struct_is_recursive(struct_id) {
            return None;
        }
        Some(helper_name(sym::load_storage_struct_array, format!("{}{lens}", struct_id.index())))
    }

    fn lower_storage_struct_array_helper(&mut self, element: Ty<'gcx>) -> Option<()> {
        // length = sload(slot)
        // array = alloc_dynamic_array(length); set_length(array, length)
        // element_slot = storage_array_data_slot(slot)
        // for i < length {
        //     array[i] = load_struct(element_slot)
        //     element_slot += element_slots
        // }
        let slot = self.builder.add_param(MirType::I256);
        self.builder.set_return_type(MirType::MEMPTR);

        let length = self.builder.sload(slot);
        let (object, layout) = self
            .builder
            .alloc_dynamic_word_array(length, AllocationSemantics::SOLIDITY_UNINITIALIZED);
        let data_slot = self.builder.storage_array_data_slot(slot);
        let preheader = self.builder.current_block();
        let header = self.builder.create_block();
        let body = self.builder.create_block();
        let exit = self.builder.create_block();
        self.builder.jump(header);
        self.builder.switch_to_block(header);
        let zero = self.builder.imm(0);
        let index = self.builder.phi(vec![(preheader, zero)]);
        let element_slot = self.builder.phi(vec![(preheader, data_slot)]);
        let condition = self.builder.lt(index, length);
        self.builder.branch(condition, body, exit);

        self.builder.switch_to_block(body);
        let value = self.load_storage_object(element, element_slot, Span::DUMMY)?;
        self.builder.memory_store_element(object, layout, index, value);
        let next_index = self.builder.add_offset(index, 1);
        let element_slots = self.cx.storage.element_slots(element, Span::DUMMY);
        let next_slot = self.builder.add_offset(element_slot, element_slots);
        let backedge = self.builder.current_block();
        self.builder.jump(header);
        self.builder.add_phi_incoming(index, backedge, next_index);
        self.builder.add_phi_incoming(element_slot, backedge, next_slot);

        self.builder.switch_to_block(exit);
        self.builder.ret([object]);
        Some(())
    }

    fn load_dynamic_storage_object(
        &mut self,
        element: Ty<'gcx>,
        slot: ValueId,
        span: Span,
    ) -> Option<ValueId> {
        let element_words = self.types.element_words(element);
        if let Some(helper) = self.ensure_storage_array_helper(element) {
            return Some(self.builder.icall(helper, vec![slot], MirType::MEMPTR));
        }

        // length = sload(slot)
        // array = alloc_dynamic_array(length)
        // for i in 0..length { array[i] = load_storage(element_slot(i)) }
        let length = self.builder.sload(slot);
        let stride = self.builder.imm(u64::from(element_words));
        let words = self.builder.checked_mul(length, stride);
        let one = self.builder.imm(1);
        let words = self.builder.checked_add(words, one);
        let word_size = self.builder.imm(32);
        let size = self.builder.checked_mul(words, word_size);
        let layout = MemoryObjectLayout::DynamicArray { element_words };
        let object = self.builder.alloc(size, AllocationSemantics::SOLIDITY_UNINITIALIZED);
        self.builder.set_memory_len(object, length);

        self.counted_loop(length, |this, index| {
            let access = this.storage_array_element_access(slot, index, element, None, span)?;
            let value = this.load_storage_value(element, access, span)?;
            let value = this.encode_memory_scalar(element, value);
            this.builder.memory_store_element(object, layout, index, value);
            Some(())
        })?;
        Some(object)
    }

    pub(super) fn store_storage_object_with_source(
        &mut self,
        ty: Ty<'gcx>,
        source_ty: Ty<'gcx>,
        slot: ValueId,
        object: ValueId,
        span: Span,
    ) -> Option<()> {
        let source_ty = source_ty.with_loc_if_ref(self.cx.gcx, DataLocation::Memory);
        let object = self.materialize_memory_argument(source_ty, object, span)?;
        // HIR types preserve the nested shape needed when fixed arrays convert to storage arrays.
        match ty.peel_refs().kind {
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => {
                // store_storage_bytes(slot, object)
                self.store_storage_bytes(slot, object)
            }
            TyKind::Struct(struct_id) => {
                // store_storage_struct(slot, object)
                let TyKind::Struct(source_struct_id) = source_ty.peel_refs().kind else {
                    return self.cx.report_unsupported(span, "storage struct conversion");
                };
                let fields = self.cx.gcx.hir.strukt(struct_id).fields.len() as u64;
                let source_fields = self.cx.gcx.hir.strukt(source_struct_id).fields.len() as u64;
                if fields != source_fields {
                    return self.cx.report_unsupported(span, "storage struct conversion");
                }
                if self.storage_struct_is_recursive(struct_id) {
                    let helper = self.ensure_recursive_storage_helper(
                        RecursiveStorageHelper::Store {
                            target: struct_id,
                            source: source_struct_id,
                        },
                        span,
                    )?;
                    let object = self.builder.cast(object, MirType::MEMPTR);
                    self.builder.icall_void(helper, vec![slot, object]);
                    return Some(());
                }
                self.store_storage_struct_fields_with_source(
                    struct_id,
                    source_struct_id,
                    slot,
                    object,
                    span,
                )
            }
            TyKind::Array(element, len) => {
                // for i in 0..len { store_storage(element_slot(i), object[i]) }
                let TyKind::Array(source_element, source_len) = source_ty.peel_refs().kind else {
                    return self.cx.report_unsupported(span, "storage array conversion");
                };
                let array_len = Some(len);
                let len = u64::try_from(len).ok()?;
                let source_len = u64::try_from(source_len).ok()?;
                let layout = self.types.memory_layout(source_ty)?;
                if let Some((size, _)) = self.cx.storage.packed_encoding(element)
                    && 32 / size.bytes() > 1
                {
                    // store_packed_array_words(slot, object[..min(len, source_len)])
                    // for each slot past the copied elements { sstore(slot, 0) }
                    let per_slot = u64::from(32 / size.bytes());
                    let copied = len.min(source_len);
                    let copied_value = self.builder.imm(copied);
                    self.store_packed_array_words(
                        element,
                        source_element,
                        layout,
                        slot,
                        object,
                        copied_value,
                    )?;
                    let copied_slots = copied.div_ceil(per_slot);
                    let defaulted_slots = len.div_ceil(per_slot) - copied_slots;
                    let defaulted_slots = self.builder.imm(defaulted_slots);
                    self.counted_loop(defaulted_slots, |this, index| {
                        let zero = this.builder.imm(0);
                        let first = this.builder.add_offset(slot, copied_slots);
                        let default_slot = this.builder.add(first, index);
                        this.builder.sstore(default_slot, zero);
                    });
                    return Some(());
                }
                let len = self.builder.imm(len);
                let source_len = self.builder.imm(source_len);
                self.counted_loop(len, |this, index| {
                    let access =
                        this.storage_array_element_access(slot, index, element, array_len, span)?;
                    let source = this.builder.create_block();
                    let default = this.builder.create_block();
                    let done = this.builder.create_block();
                    let has_source = this.builder.lt(index, source_len);
                    this.builder.branch(has_source, source, default);

                    this.builder.switch_to_block(source);
                    let value = this.builder.memory_load_element(object, layout, index);
                    let value = this.decode_memory_scalar(source_element, value);
                    this.store_storage_value_with_source(
                        element,
                        source_element,
                        access,
                        value,
                        span,
                    )?;
                    this.builder.jump(done);

                    this.builder.switch_to_block(default);
                    let value = this.default_value(element);
                    this.store_storage_value(element, access, value, span)?;
                    this.builder.jump(done);
                    this.builder.switch_to_block(done);
                    Some(())
                })?;
                Some(())
            }
            TyKind::DynArray(element) => {
                self.store_dynamic_storage_object(element, source_ty, slot, object, span)
            }
            _ => self.cx.report_unsupported(span, "storage object copy"),
        }
    }

    fn ensure_storage_bytes_helper(&mut self) -> FunctionId {
        self.lazy_helper(sym::load_storage_bytes, |_, function| {
            FunctionBuilder::build_load_storage_bytes_helper(function);
            Some(())
        })
        .expect("storage bytes helper construction cannot fail")
    }

    pub(super) fn load_storage_bytes(&mut self, slot: ValueId) -> ValueId {
        if !self.cx.share_storage_bytes {
            // object = load_storage_bytes(slot)
            return self.builder.emit_inst(InstKind::StorageBytesLoad(slot), Some(MirType::MEMPTR));
        }
        let helper = self.ensure_storage_bytes_helper();
        self.builder.icall(helper, vec![slot], MirType::MEMPTR)
    }

    /// Reads the length of a storage `bytes`/`string` value from its header slot.
    pub(super) fn storage_bytes_length(&mut self, slot: ValueId) -> ValueId {
        // length = extract_length(sload(slot))
        let (_, _, length) = decode_storage_bytes_header(&mut self.builder, slot);
        length
    }

    /// Reads the first data word and the length of a storage `bytes`/`string` value. A short
    /// value's word is its header, whose low byte holds the length.
    pub(super) fn storage_bytes_first_word(&mut self, slot: ValueId) -> (ValueId, ValueId) {
        // header = sload(slot)
        // word = is_long ? sload(storage_array_data_slot(slot)) : header
        let (header, is_long, length) = decode_storage_bytes_header(&mut self.builder, slot);
        let long_block = self.builder.create_block();
        let short_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        self.builder.branch(is_long, long_block, short_block);

        self.builder.switch_to_block(long_block);
        let data_slot = self.builder.storage_array_data_slot(slot);
        let long_word = self.builder.sload(data_slot);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(short_block);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(merge_block);
        let word = self.builder.phi(vec![(long_block, long_word), (short_block, header)]);
        (word, length)
    }

    /// Resolves one element of a storage `bytes`/`string` value to the single
    /// word that holds it, after bounds-checking the index.
    ///
    /// A short value keeps its data in the header slot, a long value keeps word
    /// `index / 32` at `storage_array_data_slot(slot) + index / 32`. The element
    /// is byte `index % 32` of that word, counted from the most significant
    /// byte, so the packed-word offset is `31 - index % 32`.
    pub(super) fn storage_bytes_byte_access(
        &mut self,
        slot: ValueId,
        index: ValueId,
    ) -> StorageAccess {
        // length = extract_length(sload(slot))
        // bounds_check(index, length)
        let (_, is_long, length) = decode_storage_bytes_header(&mut self.builder, slot);
        self.builder.bounds_check(index, length);

        // word_slot = is_long ? storage_array_data_slot(slot) + index / 32 : slot
        let long_block = self.builder.create_block();
        let short_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        self.builder.branch(is_long, long_block, short_block);

        self.builder.switch_to_block(long_block);
        let long_slot = long_storage_bytes_byte_slot(&mut self.builder, slot, index);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(short_block);
        self.builder.jump(merge_block);

        self.builder.switch_to_block(merge_block);
        let word_slot = self.builder.phi(vec![(long_block, long_slot), (short_block, slot)]);
        storage_bytes_byte_access_at(&mut self.builder, word_slot, index)
    }

    pub(super) fn store_storage_bytes(&mut self, slot: ValueId, object: ValueId) -> Option<()> {
        // store_storage_bytes(slot, object)
        let helper = self.lazy_helper(sym::store_storage_bytes, |_, function| {
            build_storage_bytes_store_helper(function);
            Some(())
        })?;
        // object = inttoptr object
        // icall store_storage_bytes(slot, object)
        let object = self.builder.cast(object, MirType::MEMPTR);
        self.builder.icall_void(helper, vec![slot, object]);
        Some(())
    }

    fn store_constant_storage_bytes(&mut self, slot: ValueId, bytes: &[u8]) {
        // store_storage_bytes_literal slot, bytes
        self.builder.store_storage_bytes_literal(slot, bytes);
    }

    fn store_dynamic_storage_object(
        &mut self,
        element: Ty<'gcx>,
        source_ty: Ty<'gcx>,
        slot: ValueId,
        object: ValueId,
        span: Span,
    ) -> Option<()> {
        let source_ty = source_ty.peel_refs();
        let source_ty = match source_ty.kind {
            TyKind::Slice(underlying) => underlying.peel_refs(),
            _ => source_ty,
        };
        let source_layout = self.types.memory_layout(source_ty)?;
        let (source_element, length) = match source_ty.kind {
            TyKind::DynArray(source_element) => (source_element, self.builder.memory_len(object)),
            TyKind::Array(source_element, source_len) => {
                let source_len = u64::try_from(source_len).ok()?;
                (source_element, self.builder.imm(source_len))
            }
            _ => return self.cx.report_unsupported(span, "storage array conversion"),
        };
        let packed = self
            .cx
            .storage
            .packed_encoding(element)
            .filter(|(size, _)| 32 / size.bytes() > 1)
            .map(|(size, encoding)| StorageLocation::packed_word(size, encoding));

        let old_length = self.builder.sload(slot);
        let needs_cleanup = self.builder.gt(old_length, length);
        let cleanup_block = self.builder.create_block();
        let write_block = self.builder.create_block();
        self.builder.branch(needs_cleanup, cleanup_block, write_block);

        // if old_length > length {
        //     packed: clear_storage_words(slot, slots(length), slots(old_length))
        //     else: for i in length..old_length { clear_storage(element_slot(i)) }
        // }
        self.builder.switch_to_block(cleanup_block);
        if let Some(location) = packed {
            let new_slots = self.packed_array_slots(length, location.size.bytes());
            let old_slots = self.packed_array_slots(old_length, location.size.bytes());
            self.builder.clear_storage_words(slot, new_slots, old_slots);
            self.builder.jump(write_block);
        } else {
            let preheader = self.builder.current_block();
            let header = self.builder.create_block();
            let body = self.builder.create_block();
            let exit = self.builder.create_block();
            self.builder.jump(header);
            self.builder.switch_to_block(header);
            let index = self.builder.phi(vec![(preheader, length)]);
            let condition = self.builder.lt(index, old_length);
            self.builder.branch(condition, body, exit);

            self.builder.switch_to_block(body);
            let access = self.storage_array_element_access(slot, index, element, None, span)?;
            self.clear_storage_access(element, access, span)?;
            let next = self.builder.add_offset(index, 1);
            let backedge = self.builder.current_block();
            self.builder.jump(header);
            self.builder.add_phi_incoming(index, backedge, next);
            self.builder.switch_to_block(exit);
            self.builder.jump(write_block);
        }

        self.builder.switch_to_block(write_block);
        // sstore(slot, length)
        // for i in 0..length { store_storage(element_slot(i), object[i]) }
        self.builder.sstore(slot, length);

        if packed.is_some() {
            let data_slot = self.builder.storage_array_data_slot(slot);
            return self.store_packed_array_words(
                element,
                source_element,
                source_layout,
                data_slot,
                object,
                length,
            );
        }

        self.counted_loop(length, |this, index| {
            let value = if this.types.memory_layout(source_element).is_some() {
                this.builder.memory_load_element_as(object, source_layout, index, MirType::MEMPTR)
            } else {
                let value = this.builder.memory_load_element(object, source_layout, index);
                this.decode_memory_scalar(source_element, value)
            };
            let access = this.storage_array_element_access(slot, index, element, None, span)?;
            this.store_storage_value_with_source(element, source_element, access, value, span)
        })
    }

    /// The number of data slots a packed array of `length` elements occupies.
    fn packed_array_slots(&mut self, length: ValueId, element_bytes: u8) -> ValueId {
        // slots = length / per_slot + (length % per_slot != 0)
        let (full_slots, remainder) =
            packed_storage_array_position(&mut self.builder, length, element_bytes);
        let has_partial_slot = self.builder.ne_zero(remainder);
        self.builder.add(full_slots, has_partial_slot)
    }

    /// Stores packed elements of a memory array one slot at a time: each slot word is built from
    /// its elements in a register and written once, padding included.
    fn store_packed_array_words(
        &mut self,
        element: Ty<'gcx>,
        source_element: Ty<'gcx>,
        source_layout: MemoryObjectLayout,
        data_slot: ValueId,
        object: ValueId,
        length: ValueId,
    ) -> Option<()> {
        // for w in 0..slots {
        //     first = w * per_slot
        //     count = min(per_slot, length - first)
        //     word = 0
        //     for j in 0..count { word |= field(object[first + j]) << j * element_bits }
        //     sstore(data_slot + w, word)
        // }
        let (size, encoding) = self.cx.storage.packed_encoding(element)?;
        let location = StorageLocation::packed_word(size, encoding);
        let per_slot = self.builder.imm(256 / u64::from(size.bits()));
        let element_bits = self.builder.imm(u64::from(size.bits()));
        let zero = self.builder.imm(0);
        let slots = self.packed_array_slots(length, size.bytes());
        self.counted_loop(slots, |this, word_index| {
            let first = this.builder.mul(word_index, per_slot);
            let rest = this.builder.sub(length, first);
            let short = this.builder.lt(rest, per_slot);
            let count = this.builder.select(short, rest, per_slot);

            // word = 0
            // for j in 0..count { word |= field(object[first + j]) << j * element_bits }
            let preheader = this.builder.current_block();
            let header = this.builder.create_block();
            let body = this.builder.create_block();
            let exit = this.builder.create_block();
            this.builder.jump(header);
            this.builder.switch_to_block(header);
            let index_in_word = this.builder.phi(vec![(preheader, zero)]);
            let word = this.builder.phi(vec![(preheader, zero)]);
            let more = this.builder.lt(index_in_word, count);
            this.builder.branch(more, body, exit);

            this.builder.switch_to_block(body);
            let index = this.builder.add(first, index_in_word);
            let value = this.builder.memory_load_element(object, source_layout, index);
            let value = this.decode_memory_scalar(source_element, value);
            this.validate_enum(element, value);
            let field = location.field_word(&mut this.builder, value);
            let shift = this.builder.mul(index_in_word, element_bits);
            let field = this.builder.shl(field, shift);
            let next_word = this.builder.or(word, field);
            let next_index = this.builder.add_offset(index_in_word, 1);
            let backedge = this.builder.current_block();
            this.builder.jump(header);
            this.builder.add_phi_incoming(index_in_word, backedge, next_index);
            this.builder.add_phi_incoming(word, backedge, next_word);

            // sstore(data_slot + w, word)
            this.builder.switch_to_block(exit);
            let word_slot = this.builder.add(data_slot, word_index);
            this.builder.sstore(word_slot, word);
            Some(())
        })
    }

    fn store_storage_struct_fields_with_source(
        &mut self,
        struct_id: solar_sema::hir::StructId,
        source_struct_id: solar_sema::hir::StructId,
        slot: ValueId,
        object: ValueId,
        span: Span,
    ) -> Option<()> {
        let source_ty = self.cx.gcx.mk_ty(TyKind::Struct(source_struct_id));
        // Only a memory object has addressable fields.
        self.types.memory_layout(source_ty)?;
        for (index, &field) in self.cx.gcx.hir.strukt(struct_id).fields.iter().enumerate() {
            let field_ty = self.cx.gcx.type_of_item(field.into());
            let location = self.cx.storage.field_location(struct_id, index)?;
            let field_slot = self.builder.add_offset(slot, location.slot);
            let value = self.builder.memory_load_field(object, index as u64);
            let source_field = self.cx.gcx.hir.strukt(source_struct_id).fields[index];
            let source_field_ty = self.cx.gcx.type_of_item(source_field.into());
            let value = self.decode_memory_scalar(source_field_ty, value);
            let access = StorageAccess { slot: field_slot, location, offset: None };
            self.store_storage_value_with_source(field_ty, source_field_ty, access, value, span)?;
        }
        Some(())
    }

    fn ensure_recursive_storage_helper(
        &mut self,
        helper: RecursiveStorageHelper,
        span: Span,
    ) -> Option<FunctionId> {
        let name = match helper {
            RecursiveStorageHelper::Store { .. } => sym::store_recursive_storage,
            RecursiveStorageHelper::Clear { .. } => sym::clear_recursive_storage,
        };
        let name = match helper {
            RecursiveStorageHelper::Store { target, source } => {
                helper_name(name, format!("{}_{}", target.index(), source.index()))
            }
            RecursiveStorageHelper::Clear { target } => helper_name(name, target.index()),
        };
        self.lazy_helper(name, |this, function| {
            let mut lowerer = FunctionLowerer::new(this.cx.reborrow(), function);
            let slot = lowerer.builder.add_param(MirType::I256);
            let lowered = match helper {
                RecursiveStorageHelper::Store { target, source } => {
                    let object = lowerer.builder.add_param(MirType::MEMPTR);
                    lowerer
                        .store_storage_struct_fields_with_source(target, source, slot, object, span)
                        .is_some()
                }
                RecursiveStorageHelper::Clear { target } => {
                    lowerer.clear_storage_struct_fields(target, slot, span).is_some()
                }
            };
            if lowered {
                // ret
                lowerer.builder.ret([]);
            }
            lowered.then_some(())
        })
    }

    pub(super) fn clear_storage_access(
        &mut self,
        ty: Ty<'gcx>,
        access: StorageAccess,
        span: Span,
    ) -> Option<()> {
        let zero = self.builder.imm(U256::ZERO);
        match ty.peel_refs().kind {
            TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String) => {
                // clear_storage_bytes(slot)
                self.clear_storage_bytes(access.slot)
            }
            TyKind::DynArray(element) => {
                // length = sload(slot)
                // sstore(slot, 0)
                // for i in 0..length { clear_storage(element_slot(i)) }
                let length = self.builder.sload(access.slot);
                self.builder.sstore(access.slot, zero);

                if let Some((size, _)) = self.cx.storage.packed_encoding(element)
                    && size.bits() < 256
                {
                    let elements_per_slot = self.builder.imm(32 / u64::from(size.bytes()));
                    let full_slots = self.builder.div(length, elements_per_slot);
                    let remainder = self.builder.mod_(length, elements_per_slot);
                    let has_partial_slot = self.builder.ne_zero(remainder);
                    let slots = self.builder.add(full_slots, has_partial_slot);
                    self.builder.clear_storage_words(access.slot, zero, slots);
                    return Some(());
                }

                self.counted_loop(length, |this, index| {
                    let element_access =
                        this.storage_array_element_access(access.slot, index, element, None, span)?;
                    this.clear_storage_access(element, element_access, span)
                })?;
            }
            TyKind::Struct(struct_id) => {
                // clear_storage_struct(slot)
                if self.storage_struct_is_recursive(struct_id) {
                    let helper = self.ensure_recursive_storage_helper(
                        RecursiveStorageHelper::Clear { target: struct_id },
                        span,
                    )?;
                    self.builder.icall_void(helper, vec![access.slot]);
                } else {
                    self.clear_storage_struct_fields(struct_id, access.slot, span)?;
                }
            }
            TyKind::Array(element, len) => {
                // for i in 0..len { clear_storage(element_slot(i)) }
                if let Some((size, _)) = self.cx.storage.packed_encoding(element)
                    && size.bits() < 256
                {
                    let slots = self.cx.storage.element_slots(ty, span);
                    let slots = self.builder.imm(slots);
                    self.counted_loop(slots, |this, index| {
                        let slot = this.builder.add(access.slot, index);
                        this.builder.sstore(slot, zero);
                    });
                    return Some(());
                }

                let array_len = Some(len);
                let len = self.builder.imm(len);
                self.counted_loop(len, |this, index| {
                    let element_access = this.storage_array_element_access(
                        access.slot,
                        index,
                        element,
                        array_len,
                        span,
                    )?;
                    this.clear_storage_access(element, element_access, span)
                })?;
            }
            TyKind::Mapping(..) => {}
            _ => {
                if let Some(offset) = access.offset {
                    self.cx.storage.store_at_offset(
                        &mut self.builder,
                        access.location,
                        access.slot,
                        offset,
                        zero,
                    );
                } else {
                    self.cx.storage.store_at(&mut self.builder, access.location, access.slot, zero);
                }
            }
        }
        Some(())
    }

    fn clear_storage_struct_fields(
        &mut self,
        struct_id: solar_sema::hir::StructId,
        slot: ValueId,
        span: Span,
    ) -> Option<()> {
        let zero = self.builder.imm(U256::ZERO);
        let mut cleared_packed_slot = None;
        for (index, &field) in self.cx.gcx.hir.strukt(struct_id).fields.iter().enumerate() {
            let field_ty = self.cx.gcx.type_of_item(field.into());
            let location = self.cx.storage.field_location(struct_id, index)?;
            let field_slot = self.builder.add_offset(slot, location.slot);
            if location.size.bits() < 256 {
                if cleared_packed_slot != Some(location.slot) {
                    self.builder.sstore(field_slot, zero);
                    cleared_packed_slot = Some(location.slot);
                }
                continue;
            }
            self.clear_storage_access(
                field_ty,
                StorageAccess { slot: field_slot, location, offset: None },
                span,
            )?;
        }
        Some(())
    }

    fn storage_struct_is_recursive(&self, struct_id: solar_sema::hir::StructId) -> bool {
        let mut visiting = FxHashSet::default();
        self.cx.gcx.hir.strukt(struct_id).fields.iter().any(|&field| {
            self.storage_type_reaches_struct(
                self.cx.gcx.type_of_item(field.into()),
                struct_id,
                &mut visiting,
            )
        })
    }

    fn storage_type_reaches_struct(
        &self,
        ty: Ty<'gcx>,
        target: solar_sema::hir::StructId,
        visiting: &mut FxHashSet<solar_sema::hir::StructId>,
    ) -> bool {
        match ty.peel_refs().kind {
            TyKind::Struct(struct_id) => {
                if struct_id == target {
                    return true;
                }
                if !visiting.insert(struct_id) {
                    return false;
                }
                self.cx.gcx.hir.strukt(struct_id).fields.iter().any(|&field| {
                    self.storage_type_reaches_struct(
                        self.cx.gcx.type_of_item(field.into()),
                        target,
                        visiting,
                    )
                })
            }
            TyKind::Array(element, _) | TyKind::DynArray(element) => {
                self.storage_type_reaches_struct(element, target, visiting)
            }
            _ => false,
        }
    }

    fn clear_storage_bytes(&mut self, slot: ValueId) {
        let (_, is_long, length) = decode_storage_bytes_header(&mut self.builder, slot);
        let zero = self.builder.imm(0);
        let word_size = self.builder.imm(32);
        let thirty_one = self.builder.imm(31);
        let rounded = self.builder.add(length, thirty_one);
        let words = self.builder.div(rounded, word_size);
        let cleanup_block = self.builder.create_block();
        let write_block = self.builder.create_block();
        self.builder.branch(is_long, cleanup_block, write_block);

        // if is_long { clear_storage_words(slot, 0, words) }
        self.builder.switch_to_block(cleanup_block);
        self.builder.clear_storage_words(slot, zero, words);
        self.builder.jump(write_block);

        // sstore(slot, 0)
        self.builder.switch_to_block(write_block);
        self.builder.sstore(slot, zero);
    }

    /// Returns the storage a state variable or a bound storage reference names.
    pub(super) fn variable_storage_access(&mut self, id: VariableId) -> Option<StorageAccess> {
        if !self.cx.gcx.hir.variable(id).is_state_variable() {
            return self.storage_refs.get(&id).copied();
        }
        let location = self.cx.storage.get(id)?;
        let slot = self.builder.imm(location.slot);
        Some(StorageAccess { slot, location, offset: None })
    }

    /// Points the storage reference `id` at `slot`, keeping its known layout.
    pub(super) fn set_storage_ref_slot(&mut self, id: VariableId, slot: ValueId) {
        // storage_ref.slot = slot
        self.storage_refs
            .entry(id)
            .or_insert(StorageAccess {
                slot,
                location: StorageLocation::word(U256::ZERO),
                offset: None,
            })
            .slot = slot;
    }

    /// Copies packed elements of a fixed-size storage array one word at a time into `object`.
    /// Each word is loaded once and its elements unpacked, the last word only up to `len`.
    fn load_packed_fixed_array(
        &mut self,
        object: ValueId,
        layout: MemoryObjectLayout,
        slot: ValueId,
        len: u64,
        element: Ty<'gcx>,
        location: StorageLocation,
    ) -> Option<()> {
        // for w in 0..words {
        //     word = sload(slot + w)
        //     first = w * per_slot
        //     count = min(per_slot, len - first)
        //     for j in 0..count { object[first + j] = unpack(word, j) }
        // }
        let bytes = u64::from(location.size.bytes());
        let per_slot = 32 / bytes;
        let words = self.builder.imm(len.div_ceil(per_slot));
        let per_slot = self.builder.imm(per_slot);
        let len = self.builder.imm(len);
        self.counted_loop(words, |this, word_index| {
            let word_slot = this.builder.add(slot, word_index);
            let word = this.builder.sload(word_slot);
            let first = this.builder.mul(word_index, per_slot);
            let rest = this.builder.sub(len, first);
            let short = this.builder.lt(rest, per_slot);
            let count = this.builder.select(short, rest, per_slot);
            this.counted_loop(count, |this, index_in_word| {
                let bits = this.builder.imm(bytes * 8);
                let shift = this.builder.mul(index_in_word, bits);
                let value = location.load_word(&mut this.builder, word, Some(shift));
                this.validate_enum(element, value);
                let value = this.encode_memory_scalar(element, value);
                // object[first + j] = value
                let index = this.builder.add(first, index_in_word);
                this.builder.memory_store_element(object, layout, index, value);
                Some(())
            })
        })
    }
}

fn decode_storage_bytes_header(
    builder: &mut FunctionBuilder<'_>,
    slot: ValueId,
) -> (ValueId, ValueId, ValueId) {
    // header = sload(slot)
    // validate_storage_bytes(header)
    // is_long, length = storage_bytes_header_parts(header)
    let header = builder.sload(slot);
    builder.validate_storage_bytes(header);
    let (is_long, length) = builder.storage_bytes_header_parts(header);
    (header, is_long, length)
}

/// The data-area slot holding byte `index` of a long storage `bytes` value.
///
/// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/YulUtilFunctions.cpp#L1637>
fn long_storage_bytes_byte_slot(
    builder: &mut FunctionBuilder<'_>,
    slot: ValueId,
    index: ValueId,
) -> ValueId {
    // word_slot = storage_array_data_slot(slot) + index / 32
    let data_slot = builder.storage_array_data_slot(slot);
    let word_shift = builder.imm(5);
    let word_index = builder.shr(index, word_shift);
    match builder.func().value_u256(word_index) {
        Some(word_index) => builder.add_offset(data_slot, word_index),
        None => builder.add(data_slot, word_index),
    }
}

/// The packed access for byte `index` of a storage `bytes` value inside
/// `word_slot`. Bytes are counted from the most significant one, so the
/// packed-word offset is `31 - index % 32`.
fn storage_bytes_byte_access_at(
    builder: &mut FunctionBuilder<'_>,
    word_slot: ValueId,
    index: ValueId,
) -> StorageAccess {
    // offset = 31 - index % 32
    let last_byte = builder.imm(31);
    let index_in_word = builder.and(index, last_byte);
    let offset = builder.sub(last_byte, index_in_word);
    let location =
        StorageLocation::packed_word(TypeSize::new_int_bits(8), StorageEncoding::FixedBytes);
    StorageAccess { slot: word_slot, location, offset: Some(offset) }
}
