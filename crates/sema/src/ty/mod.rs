use crate::{
    Source, Sources, ast,
    ast_lowering::SymbolResolver,
    ast_passes::number_literal_underscore_errors,
    builtins::{Builtin, members},
    eval::EvalErrorKind,
    hir::{self, Hir, SourceId},
    typeck::override_checker::OverrideProxy,
};
use alloy_primitives::{B256, Selector, U256, keccak256};
use solar_ast::{
    DataLocation, ElementaryType, StateMutability, TypeSize, UserDefinableOperator, Visibility,
};
use solar_data_structures::{
    BumpExt, DropArena,
    bit_set::{DenseBitSet, GrowableBitSet},
    fmt::or_list,
    graph,
    index::{IndexSlice, IndexVec},
    map::{FxBuildHasher, FxHashMap, FxHashSet},
    smallvec::SmallVec,
    trustme,
};
use solar_interface::{
    Ident, Session, Span, Symbol,
    config::CompilerStage,
    diagnostics::{DiagBuilder, DiagCtxt, ErrorGuaranteed},
    error_code,
    source_map::{FileName, SourceFile},
    sym,
};
use std::{
    any::Any,
    cell::RefCell,
    fmt,
    ops::ControlFlow,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};
use thread_local::ThreadLocal;

pub use crate::natspec::NatSpecView;

mod print;
pub(crate) use print::{Component, Literal, TySolcPrinter};
pub use print::{TyAbiPrinter, TyAbiPrinterMode};

mod common;
pub use common::{CommonTypes, EachDataLoc};

mod call_graph;
pub(crate) use call_graph::{Traced, traced_functions};

mod interner;
use interner::Interner;

mod caches;

mod expr_map;
pub(crate) use expr_map::ExprMap;

#[allow(clippy::module_inception)]
mod ty;
pub(crate) use ty::SameSourceFileLevelUserTypeError;
pub use ty::{Ty, TyConvertError, TyData, TyFlags, TyFn, TyFnKind, TyKind};

pub(crate) type FxOnceMap<K, V> = once_map::OnceMap<K, V, FxBuildHasher>;
type NatSpecContractKey = (Symbol, hir::SourceId);
type UsingDirectiveKey = usize;

/// A function exported by a contract.
#[derive(Clone, Copy, Debug)]
pub struct InterfaceFunction<'gcx> {
    /// The function ID.
    pub id: hir::FunctionId,
    /// The function 4-byte selector.
    pub selector: Selector,
    /// The function type.
    pub ty: Ty<'gcx>,
}

/// List of all the functions exported by a contract.
///
/// Return type of [`Gcx::interface_functions`].
#[derive(Clone, Copy, Debug)]
pub struct InterfaceFunctions<'gcx> {
    /// The exported functions along with their selector.
    pub functions: &'gcx [InterfaceFunction<'gcx>],
    /// The index in `functions` where the inherited functions start.
    pub inheritance_start: usize,
}

/// Sparse results produced by semantic type checking for later compiler stages.
#[derive(Clone, Debug, Default)]
pub struct TypeckResults<'gcx> {
    pub(crate) expr_types: ExprMap<Ty<'gcx>>,
    pub(crate) resolved_exprs: ExprMap<hir::Res>,
    pub(crate) resolved_callees: ExprMap<ResolvedCallee>,
    pub(crate) unsupported_udvt_operators: GrowableBitSet<hir::ExprId>,
    /// The user-defined operator function a binary/unary operator expression
    /// resolves to, keyed by the operator expression's id.
    pub(crate) user_operators: FxHashMap<hir::ExprId, hir::FunctionId>,
    /// Contracts whose base slot is a constant integer, for `constant_values` to evaluate.
    pub(crate) base_slots: Vec<(hir::ContractId, &'gcx hir::Expr<'gcx>)>,
    /// What the AST JSON reads back, recorded only when the ASTs are kept.
    pub(crate) ast: AstFacts<'gcx>,
    /// The spans of expression statements that have no effect, reported after type checking.
    pub(crate) no_effect_stmts: Vec<Span>,
}

/// The purity of the expressions that [`TypeckResults::is_pure_in`] has worked out.
pub(crate) type PureMemo = RefCell<FxHashMap<hir::ExprId, bool>>;

/// What type checking records for the AST JSON, which the writer cannot read back from the HIR.
#[derive(Clone, Debug, Default)]
pub(crate) struct AstFacts<'gcx> {
    /// The expressions that are lvalues in solc's sense, where it takes more than their kind to
    /// tell: members, and tuples that are written to.
    pub(crate) lvalues: FxHashSet<hir::ExprId>,
    /// The type solc gives an expression where it differs from the type of type checking: the
    /// common type of the operands of a comparison or a logical operation.
    pub(crate) solc_tys: FxHashMap<hir::ExprId, Ty<'gcx>>,
    /// The Yul identifiers that name a variable or a library, with their suffix, ordered by
    /// position.
    pub(crate) yul_references: Vec<YulReference>,
}

/// A Yul identifier that names a variable or a library, such as `x`, `x.slot` or `L`.
#[derive(Clone, Copy, Debug)]
pub struct YulReference {
    /// The span of the identifier, with its suffix.
    pub span: Span,
    /// The suffix of the identifier: `slot`, `offset`, `length`, `address` or `selector`.
    pub suffix: Option<Symbol>,
    /// The variable or library the identifier names.
    pub declaration: hir::ItemId,
}

/// The target selected for a call callee expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResolvedCallee {
    pub res: hir::Res,
    /// Whether this member call was attached to the receiver through `using for`.
    pub attached: bool,
}

impl ResolvedCallee {
    #[inline]
    pub fn new(res: hir::Res, attached: bool) -> Self {
        Self { res, attached }
    }
}

/// Parameter names available for a callable's visible arguments.
pub type CallableParamNames = SmallVec<[Option<Symbol>; 8]>;

/// The source declaration used for a callable's parameter names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallableParamSource {
    /// A function-like declaration.
    Function {
        /// The function ID.
        id: hir::FunctionId,
        /// Whether the leading receiver parameter is not visible at the call site.
        ///
        /// Attached member calls strip the receiver from the visible call parameters,
        /// but named arguments still come from the original function declaration.
        skips_receiver: bool,
    },
    /// A variable declared with a function type.
    FunctionType(hir::VariableId),
    /// A struct constructor.
    Struct(hir::StructId),
    /// An event invocation.
    Event(hir::EventId),
    /// An error invocation.
    Error(hir::ErrorId),
    /// A builtin with named parameters.
    Builtin(Builtin),
}

/// The visible signature of a callable expression.
#[derive(Clone, Copy, Debug)]
pub struct CallableSignature<'gcx> {
    /// The visible parameter types at the call site.
    pub parameters: &'gcx [Ty<'gcx>],
    /// The return types.
    pub returns: &'gcx [Ty<'gcx>],
    /// The declaration source for parameter names, if one exists.
    pub param_source: Option<CallableParamSource>,
}

impl<'gcx> TypeckResults<'gcx> {
    /// Returns the type inferred for the given expression, if available.
    #[inline]
    pub fn type_of_expr(&self, id: hir::ExprId) -> Option<Ty<'gcx>> {
        self.expr_types.get(&id).copied()
    }

    /// Returns the target selected for an expression, if available.
    #[inline]
    pub fn resolved_expr(&self, expr: &hir::Expr<'_>) -> Option<hir::Res> {
        let expr = expr.peel_parens();
        self.resolved_callee(expr.id)
            .map(|callee| callee.res)
            .or_else(|| self.resolved_exprs.get(&expr.id).copied())
            .or_else(|| expr.as_res())
    }

    /// Returns the overload/member target selected for a call callee expression, if available.
    #[inline]
    pub fn resolved_callee(&self, id: hir::ExprId) -> Option<ResolvedCallee> {
        self.resolved_callees.get(&id).copied()
    }

    /// Returns the selected builtin target for a call callee expression, if available.
    #[inline]
    pub fn builtin_callee(&self, id: hir::ExprId) -> Option<Builtin> {
        match self.resolved_callee(id)?.res {
            hir::Res::Builtin(builtin) => Some(builtin),
            _ => None,
        }
    }

    /// Returns whether codegen cannot lower the user-defined operator used by this expression.
    #[inline]
    pub fn unsupported_udvt_operator(&self, id: hir::ExprId) -> bool {
        self.unsupported_udvt_operators.contains(id)
    }

    /// Returns the user-defined operator function this operator expression
    /// resolves to, if any.
    #[inline]
    pub fn user_operator(&self, id: hir::ExprId) -> Option<hir::FunctionId> {
        self.user_operators.get(&id).copied()
    }

    /// Returns the type solc gives the expression where it differs from [`Self::type_of_expr`],
    /// if the ASTs are kept.
    #[inline]
    pub fn solc_ty(&self, id: hir::ExprId) -> Option<Ty<'gcx>> {
        self.ast.solc_tys.get(&id).copied()
    }

    /// Returns the Yul identifiers in `span` that name a variable, if the ASTs are kept.
    pub fn yul_references(&self, span: Span) -> &[YulReference] {
        let references = &self.ast.yul_references;
        let start = references.partition_point(|r| r.span.lo() < span.lo());
        let len = references[start..].partition_point(|r| r.span.hi() <= span.hi());
        &references[start..start + len]
    }
}

impl<'gcx> InterfaceFunctions<'gcx> {
    /// Returns all the functions.
    pub fn all(&self) -> &'gcx [InterfaceFunction<'gcx>] {
        self.functions
    }

    /// Returns the defined functions.
    pub fn own(&self) -> &'gcx [InterfaceFunction<'gcx>] {
        &self.functions[..self.inheritance_start]
    }

    /// Returns the inherited functions.
    pub fn inherited(&self) -> &'gcx [InterfaceFunction<'gcx>] {
        &self.functions[self.inheritance_start..]
    }
}

impl<'gcx> std::ops::Deref for InterfaceFunctions<'gcx> {
    type Target = &'gcx [InterfaceFunction<'gcx>];

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.functions
    }
}

impl<'gcx> IntoIterator for InterfaceFunctions<'gcx> {
    type Item = &'gcx InterfaceFunction<'gcx>;
    type IntoIter = std::slice::Iter<'gcx, InterfaceFunction<'gcx>>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.functions.iter()
    }
}

/// Recursiveness of a type.
#[derive(Clone, Copy, Debug)]
pub enum Recursiveness {
    /// Not recursive.
    None,
    /// Recursive through indirection.
    Recursive,
    /// Recursive through direct reference. An error has already been emitted.
    Infinite(ErrorGuaranteed),
}

impl Recursiveness {
    /// Returns `true` if the type is not recursive.
    #[inline]
    pub fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    /// Returns `true` if the type is recursive.
    #[inline]
    pub fn is_recursive(self) -> bool {
        !self.is_none()
    }
}

/// The reference chains from a struct.
#[derive(Clone, Copy, Debug)]
struct StructChains {
    /// The number of structs in the longest chain of direct references, which skip only
    /// fixed-size arrays, or `None` if such a chain reaches a cycle.
    direct_depth: Option<u32>,
    /// Whether a chain of any references reaches a cycle.
    reaches_cycle: bool,
    /// The strongly connected component of the struct in the graph of any references.
    component: usize,
}

/// How an internal call resolves in the most-derived contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallDispatch {
    /// The call runs the function it names.
    Static,
    /// The call runs the most-derived override.
    Virtual,
    /// A `super` call from the given contract runs the next override in the linearization.
    Super(hir::ContractId),
}

/// Reference to the [global context](GlobalCtxt).
#[derive(Clone, Copy)]
pub struct Gcx<'gcx>(&'gcx GlobalCtxt<'gcx>);

impl<'gcx> std::ops::Deref for Gcx<'gcx> {
    type Target = &'gcx GlobalCtxt<'gcx>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'gcx> fmt::Debug for Gcx<'gcx> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Transparent wrapper around `&'gcx mut GlobalCtxt<'gcx>`.
///
/// This uses a raw pointer because using `&mut` directly would make `'gcx` covariant and this just
/// is too annoying/impossible to deal with.
/// Since it's only used internally (`pub(crate)`), this is fine.
#[repr(transparent)]
pub(crate) struct GcxMut<'gcx>(*mut GlobalCtxt<'gcx>);

impl<'gcx> GcxMut<'gcx> {
    #[inline(always)]
    pub(crate) fn new(gcx: &mut GlobalCtxt<'gcx>) -> Self {
        Self(gcx)
    }

    #[inline(always)]
    pub(crate) fn get(&self) -> Gcx<'gcx> {
        unsafe { Gcx(&*self.0) }
    }

    #[inline(always)]
    pub(crate) fn get_mut(&mut self) -> &'gcx mut GlobalCtxt<'gcx> {
        unsafe { &mut *self.0 }
    }
}

impl<'gcx> std::ops::Deref for GcxMut<'gcx> {
    type Target = &'gcx mut GlobalCtxt<'gcx>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        unsafe { core::mem::transmute(self) }
    }
}

impl<'gcx> std::ops::DerefMut for GcxMut<'gcx> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { core::mem::transmute(self) }
    }
}

#[cfg(test)]
fn _gcx_traits() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Gcx<'static>>();
}

struct AtomicCompilerStage(AtomicUsize);

impl AtomicCompilerStage {
    fn new() -> Self {
        Self(AtomicUsize::new(usize::MAX))
    }

    fn set(&self, stage: CompilerStage) {
        self.0.store(stage as usize, Ordering::Relaxed);
    }

    fn get(&self) -> Option<CompilerStage> {
        let stage = self.0.load(Ordering::Relaxed);
        if stage == usize::MAX { None } else { Some(CompilerStage::from_repr(stage).unwrap()) }
    }
}

/// The global compilation context.
pub struct GlobalCtxt<'gcx> {
    pub sess: &'gcx Session,
    pub sources: Sources<'gcx>,
    pub(crate) symbol_resolver: SymbolResolver<'gcx>,
    pub hir: Hir<'gcx>,
    stage: AtomicCompilerStage,

    pub types: CommonTypes<'gcx>,
    typeck_results: OnceLock<TypeckResults<'gcx>>,

    pub(crate) ast_arenas: ThreadLocal<ast::Arena>,
    pub(crate) hir_arenas: ThreadLocal<hir::Arena>,
    cached_arenas: ThreadLocal<DropArena>,
    interner: Interner<'gcx>,
    cache: Cache<'gcx>,
    pub(crate) const_eval_cache: crate::eval::ConstEvalCache,
    pub(crate) override_index: OnceLock<crate::typeck::override_checker::OverrideIndex<'gcx>>,
    codegen_state: OnceLock<Box<dyn Any + Send + Sync>>,
    plugins: OnceLock<Result<Vec<Arc<solar_pass_plugin::host::NativePlugin>>, String>>,
}

impl fmt::Debug for GlobalCtxt<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlobalCtxt")
            .field("stage", &self.stage.get())
            .field("sess", self.sess)
            .field("sources", &self.sources.len())
            .finish_non_exhaustive()
    }
}

impl<'gcx> GlobalCtxt<'gcx> {
    pub(crate) fn new(sess: &'gcx Session) -> Self {
        let interner = Interner::new();
        let hir_arenas = ThreadLocal::<hir::Arena>::new();
        Self {
            sess,
            sources: Sources::new(),
            symbol_resolver: SymbolResolver::new(&sess.dcx),
            hir: Hir::new(),
            stage: AtomicCompilerStage::new(),

            // SAFETY: stable address because ThreadLocal holds the arenas through indirection.
            types: CommonTypes::new(
                &interner,
                unsafe { trustme::decouple_lt(&hir_arenas) }.get_or_default().bump(),
            ),
            typeck_results: Default::default(),

            ast_arenas: ThreadLocal::new(),
            hir_arenas,
            cached_arenas: ThreadLocal::new(),
            interner,
            cache: Cache::default(),
            const_eval_cache: Default::default(),
            override_index: OnceLock::new(),
            codegen_state: OnceLock::new(),
            plugins: OnceLock::new(),
        }
    }
}

impl<'gcx> Gcx<'gcx> {
    pub(crate) fn new(gcx: &'gcx GlobalCtxt<'gcx>) -> Self {
        Self(gcx)
    }

    /// Returns the state that code generation keeps for this compilation, created on first use.
    ///
    /// The state is dropped with the global context, so it never outlives the compilation. It
    /// holds one type, as sema does not know code generation's: every caller names the same `T`.
    ///
    /// # Panics
    ///
    /// Panics if the state was created with another type.
    pub fn codegen_state<T: Any + Send + Sync + Default>(self) -> &'gcx T {
        let state = self.0.codegen_state.get_or_init(|| Box::new(T::default()));
        state.downcast_ref().expect("code generation state has another type")
    }

    /// Loads explicitly requested plugins once for all compiler stages.
    pub fn plugins(
        self,
    ) -> solar_interface::Result<&'gcx [Arc<solar_pass_plugin::host::NativePlugin>]> {
        let plugins = self.0.plugins.get_or_init(|| {
            let plugins = self
                .sess
                .opts
                .unstable
                .load_pass_plugin
                .iter()
                .map(|path| {
                    // Native plugins live on the host filesystem, not the source loader.
                    #[allow(clippy::disallowed_methods)]
                    let path = std::fs::canonicalize(path).map_err(|error| {
                        format!("cannot open pass plugin `{}`: {error}", path.display())
                    })?;
                    // SAFETY: Explicit command-line loading opts into trusted native code.
                    unsafe { solar_pass_plugin::host::NativePlugin::load(&path) }.map(Arc::new)
                })
                .collect::<Result<Vec<_>, String>>()?;
            crate::plugins::validate(&plugins)?;
            Ok(plugins)
        });
        plugins.as_deref().map_err(|error| self.dcx().err(error.clone()).emit())
    }

    /// Returns the current compiler stage.
    pub fn stage(&self) -> Option<CompilerStage> {
        self.stage.get()
    }

    pub(crate) fn advance_stage(&self, to: CompilerStage) -> ControlFlow<()> {
        let from = self.stage();
        let result = self.advance_stage_(to);
        trace!(?from, ?to, ?result, "advance stage");
        result
    }

    fn advance_stage_(&self, to: CompilerStage) -> ControlFlow<()> {
        let current = self.stage();

        // Special case: allow calling `parse` multiple times while currently parsing.
        if to == CompilerStage::Parsing && current == Some(to) {
            return ControlFlow::Continue(());
        }

        let next = CompilerStage::next_opt(current);
        if next.is_none_or(|next| to != next) {
            let current_s = match current {
                Some(s) => s.to_str(),
                None => "none",
            };
            let next_s = match next {
                Some(s) => &format!("`{s}`"),
                None => "none (current stage is the last)",
            };
            self.dcx()
                .bug(format!(
                    "invalid compiler stage transition: cannot advance from `{current_s}` to `{to}`"
                ))
                .note(format!("expected next stage: {next_s}"))
                .note("stages must be advanced sequentially")
                .emit();
        }

        if let Some(current) = current
            && self.sess.stop_after(current)
        {
            return ControlFlow::Break(());
        }

        self.stage.set(to);
        ControlFlow::Continue(())
    }

    /// Returns the diagnostics context.
    pub fn dcx(self) -> &'gcx DiagCtxt {
        &self.sess.dcx
    }

    pub fn arena(self) -> &'gcx hir::Arena {
        self.hir_arenas.get_or_default()
    }

    pub fn bump(self) -> &'gcx bumpalo::Bump {
        self.arena().bump()
    }

    /// Returns the arena for cached values that own heap memory.
    pub(crate) fn cached_arena(self) -> &'gcx DropArena {
        self.cached_arenas.get_or_default()
    }

    /// Allocates a value in the arena.
    ///
    /// The arena never runs destructors, so `T` must not need drop. Allocate values that own
    /// heap memory with `cached_arena` instead.
    pub fn alloc<T>(self, value: T) -> &'gcx T {
        const { assert!(!std::mem::needs_drop::<T>(), "arena values must not need drop") };
        self.bump().alloc(value)
    }

    pub fn mk_ty(self, kind: TyKind<'gcx>) -> Ty<'gcx> {
        self.interner.intern_ty(self.bump(), kind)
    }

    pub fn mk_tys(self, tys: &[Ty<'gcx>]) -> &'gcx [Ty<'gcx>] {
        self.interner.intern_tys(self.bump(), tys)
    }

    pub fn mk_ty_iter(self, tys: impl Iterator<Item = Ty<'gcx>>) -> &'gcx [Ty<'gcx>] {
        self.interner.intern_ty_iter(self.bump(), tys)
    }

    pub fn mk_ty_tuple(self, tys: &'gcx [Ty<'gcx>]) -> Ty<'gcx> {
        self.mk_ty(TyKind::Tuple(tys))
    }

    pub(crate) fn mk_item_tys<T: Into<hir::ItemId> + Copy>(self, ids: &[T]) -> &'gcx [Ty<'gcx>] {
        self.mk_ty_iter(ids.iter().map(|&id| self.type_of_item(id.into())))
    }

    pub fn mk_ty_string_literal(self, s: &[u8]) -> Ty<'gcx> {
        self.mk_ty(TyKind::StringLiteral(std::str::from_utf8(s).is_ok(), s.len()))
    }

    /// Creates an integer literal type.
    ///
    /// # Panics
    ///
    /// Panics if `bits` does not fit in a `u16`, which literal arithmetic never needs.
    pub fn mk_ty_int_literal(self, negative: bool, bits: u64) -> Ty<'gcx> {
        self.mk_ty_int_literal_with_fixed_bytes(negative, bits, None)
    }

    /// Creates an integer literal type.
    ///
    /// # Panics
    ///
    /// Panics if `bits` does not fit in a `u16`, which literal arithmetic never needs.
    pub fn mk_ty_int_literal_with_fixed_bytes(
        self,
        negative: bool,
        bits: u64,
        compatible_fixed_bytes: Option<TypeSize>,
    ) -> Ty<'gcx> {
        let bits = u16::try_from(bits.max(1)).expect("integer literal is too wide");
        self.mk_ty(TyKind::IntLiteral(negative, bits, compatible_fixed_bytes))
    }

    pub fn mk_ty_fn(self, ptr: TyFn<'gcx>) -> Ty<'gcx> {
        self.mk_ty(TyKind::Fn(self.interner.intern_ty_fn(self.bump(), ptr)))
    }

    /// Returns the type inferred for the given expression, if available.
    ///
    /// Expression types are populated by the type checker.
    #[inline]
    pub fn type_of_expr(self, id: hir::ExprId) -> Option<Ty<'gcx>> {
        self.typeck_results.get()?.type_of_expr(id)
    }

    /// Returns the target selected for an expression, if available.
    ///
    /// This uses the type checker's selection for overloaded identifiers, member accesses, and
    /// call callees. Identifier expressions with a single name-resolution candidate do not need a
    /// type-checker entry and resolve directly from HIR.
    pub fn resolved_expr(self, expr: &hir::Expr<'_>) -> Option<hir::Res> {
        if let Some(results) = self.typeck_results.get() {
            return results.resolved_expr(expr);
        }
        expr.as_res()
    }

    /// Resolves an identifier, or a member access on a contract, module or builtin name, from
    /// name resolution alone.
    ///
    /// Unlike [`resolved_expr`](Self::resolved_expr), this does not need type checking, so it
    /// also works on sources that are not type checked yet. Overloaded names resolve to nothing.
    pub fn resolve_path_expr(self, expr: &hir::Expr<'_>) -> Option<hir::Res> {
        match expr.kind {
            hir::ExprKind::Ident(&[res]) => Some(res),
            hir::ExprKind::Member(base, member) => {
                let scope = self.symbol_resolver.scope_of(self.resolve_path_expr(base)?)?;
                // A public variable also declares its getter.
                let mut declarations = scope.resolve(member)?.iter().map(|d| d.res).filter(|res| {
                    !res.as_function().is_some_and(|f| self.hir.function(f).is_getter())
                });
                let res = declarations.next()?;
                declarations.next().is_none().then_some(res)
            }
            _ => None,
        }
    }

    /// Returns the variable selected for an expression, if available.
    #[inline]
    pub fn resolved_variable(self, expr: &hir::Expr<'_>) -> Option<hir::VariableId> {
        self.resolved_expr(expr)?.as_variable()
    }

    /// Returns the function selected for an expression, if available.
    #[inline]
    pub fn resolved_function(self, expr: &hir::Expr<'_>) -> Option<hir::FunctionId> {
        self.resolved_expr(expr)?.as_function()
    }

    /// Returns the state mutability that evaluating an expression requires, as the view and pure
    /// checker infers it: `NonPayable` or `Payable` when the expression can write state.
    pub fn expr_state_mutability(self, expr: &'gcx hir::Expr<'gcx>) -> StateMutability {
        crate::typeck::view_pure_checker::expr_mutability(self, expr)
    }

    /// Returns the builtin selected for an expression, if available.
    #[inline]
    pub fn resolved_builtin(self, expr: &hir::Expr<'_>) -> Option<Builtin> {
        self.resolved_expr(expr)?.as_builtin()
    }

    /// Returns the source argument at the given visible parameter index.
    ///
    /// Named arguments are reordered into the selected callable's declaration order. For an
    /// attached `using for` call, the implicit receiver is not part of this indexing. Positional
    /// variadic calls are indexed by their source arguments, and explicit type conversions expose
    /// their single argument at index zero.
    ///
    /// Returns `None` if type checking did not identify a callable target. This query maps source
    /// arguments but does not revalidate their types.
    pub fn call_arg(
        self,
        call: &hir::Expr<'gcx>,
        parameter_index: usize,
    ) -> Option<&'gcx hir::Expr<'gcx>> {
        let (callee, args, _) = call.peel_parens().as_call()?;
        let callee_ty = self.type_of_expr(callee.id)?;
        let signature = self.callable_signature_of_ty(callee_ty);

        let parameter_names = match args.kind {
            hir::CallArgsKind::Unnamed(_) => {
                let valid_index = signature.is_some_and(|signature| {
                    parameter_index < signature.parameters.len()
                        || signature
                            .parameters
                            .last()
                            .is_some_and(|ty| matches!(ty.kind, TyKind::Variadic))
                }) || matches!(callee_ty.kind, TyKind::Type(_))
                    && parameter_index == 0;
                if !valid_index {
                    return None;
                }
                None
            }
            hir::CallArgsKind::Named(_) => {
                let signature = signature?;
                if parameter_index >= signature.parameters.len() {
                    return None;
                }
                let source = self.call_param_source(callee).or(signature.param_source)?;
                Some(self.callable_param_names(source))
            }
        };
        args.argument_for_parameter(parameter_index, parameter_names.as_deref())
    }

    /// Returns the parameter-name source for a type-checked call callee.
    ///
    /// The selected callable type takes precedence. Syntax and builtin semantics only recover
    /// parameter names when the selected signature does not carry a declaration source.
    pub fn call_param_source(self, callee: &hir::Expr<'_>) -> Option<CallableParamSource> {
        let callee = callee.split_call_options().0;
        if let Some(source) = self
            .type_of_expr(callee.id)
            .and_then(|ty| self.callable_signature_of_ty(ty))
            .and_then(|signature| signature.param_source)
        {
            return Some(source);
        }

        if let Some(id) = self.resolved_variable(callee)
            && matches!(self.hir.variable(id).ty.kind, hir::TypeKind::Function(_))
        {
            return Some(CallableParamSource::FunctionType(id));
        }
        if let hir::ExprKind::New(hir_ty) = &callee.kind
            && let TyKind::Contract(id) = self.type_of_hir_ty(hir_ty).kind
            && let Some(id) = self.hir.contract(id).ctor
        {
            return Some(CallableParamSource::Function { id, skips_receiver: false });
        }
        if let Some(builtin) = self.resolved_builtin(callee)
            && matches!(builtin, Builtin::AbiDecode)
        {
            return Some(CallableParamSource::Builtin(builtin));
        }
        None
    }

    /// Returns the overload/member target selected for a call callee expression, if available.
    #[inline]
    pub fn resolved_callee(self, id: hir::ExprId) -> Option<ResolvedCallee> {
        self.typeck_results.get()?.resolved_callee(id)
    }

    /// Returns the target selected for a full call expression.
    ///
    /// This preserves whether a member call is attached through `using for` and may resolve to a
    /// function-typed variable rather than a function declaration.
    #[inline]
    pub fn resolved_call(self, expr: &hir::Expr<'gcx>) -> Option<ResolvedCallee> {
        let hir::ExprKind::Call(callee, ..) = expr.peel_parens().kind else { return None };
        self.resolved_callee(callee.split_call_options().0.id)
    }

    /// Resolves every segment of a source path in its source and contract scopes.
    pub fn source_path_resolutions(
        self,
        segments: &[Ident],
        source: hir::SourceId,
        contract: Option<hir::ContractId>,
    ) -> Option<Vec<Vec<hir::Res>>> {
        self.symbol_resolver.source_path_resolutions(&self.hir, segments, source, contract)
    }

    /// Iterates declarations in an existing contract scope.
    pub fn contract_scope_declarations(
        self,
        contract: hir::ContractId,
    ) -> impl Iterator<Item = hir::Res> + 'gcx {
        self.symbol_resolver.contract_scopes[contract]
            .iter()
            .flat_map(|(_, declarations)| declarations.iter().map(|declaration| declaration.res))
    }

    /// Returns symbol references in validated local NatSpec tags.
    pub fn natspec_references(
        self,
        item: hir::ItemId,
    ) -> impl Iterator<Item = (Span, SmallVec<[hir::Res; 1]>)> + 'gcx {
        crate::natspec::references(self, item)
    }

    /// Resolves a contract name, or a path such as `M.Base`, within a source's scope for NatSpec
    /// `@inheritdoc`.
    pub fn natspec_contract(self, name: Symbol, source: hir::SourceId) -> Option<hir::ContractId> {
        self.natspec_contract_in_source((name, source))
    }

    /// Returns the `@custom:solar-*` tags that document `item`.
    pub fn solar_tags(self, item: hir::ItemId) -> crate::natspec::SolarTags {
        crate::natspec::solar_tags(self, item)
    }

    /// Returns the resolved NatSpec doc comments for the given doc ID.
    ///
    /// This preserves the flat representation used by compiler outputs. Use [`Gcx::natspec_view`]
    /// when documentation must be associated with the current item's parameter or return positions.
    pub fn natspec_doc_comments(self, id: hir::DocId) -> &'gcx [hir::NatSpecItem] {
        if id.is_empty() { &[] } else { self.natspec_resolution(self.hir.doc(id).item).items() }
    }

    /// Returns whether codegen cannot lower the user-defined operator used by this expression.
    #[inline]
    pub fn unsupported_udvt_operator(self, id: hir::ExprId) -> bool {
        self.typeck_results.get().is_some_and(|results| results.unsupported_udvt_operator(id))
    }

    /// Returns whether the type-checked expression is a compile-time constant.
    pub(crate) fn is_pure(self, memo: &PureMemo, expr: &hir::Expr<'gcx>) -> bool {
        self.typeck_results.get().is_some_and(|results| results.is_pure_in(self, Some(memo), expr))
    }

    /// Returns the user-defined operator function this operator expression
    /// resolves to, if any.
    #[inline]
    pub fn user_operator(self, id: hir::ExprId) -> Option<hir::FunctionId> {
        self.typeck_results.get()?.user_operator(id)
    }

    /// Returns whether the type-checked expression is an lvalue, in solc's sense, if the ASTs are
    /// kept.
    #[inline]
    pub fn is_lvalue(self, expr: &hir::Expr<'gcx>) -> bool {
        self.typeck_results.get().is_some_and(|results| results.is_lvalue(expr))
    }

    /// Returns the type solc gives the expression where it differs from [`Self::type_of_expr`], if
    /// the ASTs are kept.
    #[inline]
    pub fn solc_ty(self, id: hir::ExprId) -> Option<Ty<'gcx>> {
        self.typeck_results.get()?.solc_ty(id)
    }

    /// Returns the Yul identifiers in `span` that name a variable, if the ASTs are kept.
    pub fn yul_references(self, span: Span) -> &'gcx [YulReference] {
        self.typeck_results.get().map_or(&[], |results| results.yul_references(span))
    }

    /// Returns the contracts whose base slot is a constant integer, with the base slot.
    pub(crate) fn typeck_no_effect_stmts(self) -> &'gcx [Span] {
        self.typeck_results.get().map_or(&[], |results| &results.no_effect_stmts)
    }

    pub(crate) fn typeck_base_slots(self) -> &'gcx [(hir::ContractId, &'gcx hir::Expr<'gcx>)] {
        self.typeck_results.get().map_or(&[], |results| &results.base_slots)
    }

    /// Returns whether sparse type-checker results are available for codegen queries.
    #[inline]
    pub fn has_typeck_results(self) -> bool {
        self.typeck_results.get().is_some()
    }

    pub(crate) fn set_typeck_results(self, results: TypeckResults<'gcx>) {
        if self.typeck_results.set(results).is_err() {
            self.dcx().bug("typeck results are already initialized").emit();
        }
    }

    pub fn mk_ty_variadic(self) -> Ty<'gcx> {
        self.mk_ty(TyKind::Variadic)
    }

    pub fn mk_ty_fn_with_kind(
        self,
        kind: TyFnKind,
        parameters: &[Ty<'gcx>],
        state_mutability: StateMutability,
        returns: &[Ty<'gcx>],
    ) -> Ty<'gcx> {
        self.mk_ty_fn(TyFn {
            kind,
            parameters: self.mk_tys(parameters),
            returns: self.mk_tys(returns),
            state_mutability: fn_state_mutability(kind, state_mutability),
            function_id: None,
            attached: false,
        })
    }

    pub(crate) fn mk_builtin_fn(
        self,
        parameters: &[Ty<'gcx>],
        state_mutability: StateMutability,
        returns: &[Ty<'gcx>],
    ) -> Ty<'gcx> {
        self.mk_ty_fn_with_kind(TyFnKind::Builtin, parameters, state_mutability, returns)
    }

    pub(crate) fn mk_yul_builtin_fn(self, parameters: usize, returns: usize) -> Ty<'gcx> {
        let parameters = vec![self.types.uint(256); parameters];
        let returns = vec![self.types.uint(256); returns];
        self.mk_builtin_fn(&parameters, StateMutability::NonPayable, &returns)
    }

    pub(crate) fn mk_creation_fn(
        self,
        parameters: &[Ty<'gcx>],
        state_mutability: StateMutability,
        returns: &[Ty<'gcx>],
    ) -> Ty<'gcx> {
        self.mk_ty_fn_with_kind(TyFnKind::Creation, parameters, state_mutability, returns)
    }

    pub(crate) fn mk_builtin_mod(self, builtin: Builtin) -> Ty<'gcx> {
        self.mk_ty(TyKind::BuiltinModule(builtin))
    }

    pub fn mk_ty_misc_err(self) -> Ty<'gcx> {
        if let Err(e) = self.dcx().has_errors() {
            self.mk_ty_err(e)
        } else {
            self.dcx().bug("mk_ty_misc_err: no errors").emit()
        }
    }

    #[inline]
    pub fn mk_ty_err(self, guar: ErrorGuaranteed) -> Ty<'gcx> {
        const { assert!(std::mem::size_of::<ErrorGuaranteed>() == 0) }
        let _ = guar;
        self.types.__err_do_not_use
    }

    /// Returns the source file with the given path, if it exists.
    pub fn get_file(self, name: impl Into<FileName>) -> Option<Arc<SourceFile>> {
        self.sess.source_map().get_file(name)
    }

    /// Returns the AST source at the given path, if it exists.
    pub fn get_ast_source(
        self,
        name: impl Into<FileName>,
    ) -> Option<(SourceId, &'gcx Source<'gcx>)> {
        let file = self.get_file(name)?;
        self.sources.get_file(&file)
    }

    /// Returns the HIR source at the given path, if it exists.
    pub fn get_hir_source(
        self,
        name: impl Into<FileName>,
    ) -> Option<(SourceId, &'gcx hir::Source<'gcx>)> {
        let file = self.get_file(name)?;
        self.hir.sources.iter_enumerated().find(|(_, source)| Arc::ptr_eq(&source.file, &file))
    }

    /// Returns the name of the given item.
    ///
    /// # Panics
    ///
    /// Panics if the item has no name, such as unnamed function parameters.
    pub fn item_name(self, id: impl Into<hir::ItemId>) -> Ident {
        let id = id.into();
        self.item_name_opt(id).unwrap_or_else(|| panic!("item_name: missing name for item {id:?}"))
    }

    /// Returns the canonical name of the given item.
    ///
    /// This is the name of the item prefixed by the name of the contract it belongs to.
    pub fn item_canonical_name(self, id: impl Into<hir::ItemId>) -> impl fmt::Display {
        self.item_canonical_name_(id.into())
    }
    fn item_canonical_name_(self, id: hir::ItemId) -> impl fmt::Display {
        let name = self.item_name(id);
        let contract = self.hir.item(id).contract().map(|id| self.item_name(id));
        fmt::from_fn(move |f| {
            if let Some(contract) = contract {
                write!(f, "{contract}.")?;
            }
            write!(f, "{name}")
        })
    }

    /// Returns the fully qualified name of the contract.
    pub fn contract_fully_qualified_name(
        self,
        id: hir::ContractId,
    ) -> impl fmt::Display + use<'gcx> {
        fmt::from_fn(move |f| {
            let c = self.hir.contract(id);
            let source = self.hir.source(c.source);
            write!(f, "{}:{}", source.file.name.display(), c.name)
        })
    }

    /// Returns an iterator over the fields of the given item.
    ///
    /// Accepts structs, functions, errors, and events.
    pub fn item_fields(
        self,
        id: impl Into<hir::ItemId>,
    ) -> impl Iterator<Item = (Ty<'gcx>, hir::VariableId)> {
        self.item_fields_(id.into())
    }

    fn item_fields_(self, id: hir::ItemId) -> impl Iterator<Item = (Ty<'gcx>, hir::VariableId)> {
        let tys = if let hir::ItemId::Struct(id) = id {
            self.struct_field_types(id)
        } else {
            self.item_parameter_types(id)
        };
        let params = self.item_parameters(id);
        debug_assert_eq!(tys.len(), params.len());
        std::iter::zip(tys.iter().copied(), params.iter().copied())
    }

    /// Returns the parameter variable declarations of the given function-like item.
    ///
    /// Also accepts structs.
    ///
    /// # Panics
    ///
    /// Panics if the item is not a function-like item or a struct.
    pub fn item_parameters(self, id: impl Into<hir::ItemId>) -> &'gcx [hir::VariableId] {
        let id = id.into();
        self.item_parameters_opt(id)
            .unwrap_or_else(|| panic!("item_parameters: invalid item {id:?}"))
    }

    /// Returns the parameter variable declarations of the given function-like item.
    ///
    /// Also accepts structs.
    pub fn item_parameters_opt(
        self,
        id: impl Into<hir::ItemId>,
    ) -> Option<&'gcx [hir::VariableId]> {
        self.hir.item(id).parameters()
    }

    /// Returns the return variable declarations of the given function-like item.
    ///
    /// # Panics
    ///
    /// Panics if the item is not a function-like item.
    pub fn item_parameter_types(self, id: impl Into<hir::ItemId>) -> &'gcx [Ty<'gcx>] {
        let id = id.into();
        self.item_parameter_types_opt(id)
            .unwrap_or_else(|| panic!("item_parameter_types: invalid item {id:?}"))
    }

    /// Returns the return variable declarations of the given function-like item.
    ///
    /// # Panics
    ///
    /// Panics if the item is not a function-like item.
    pub fn item_parameter_types_opt(self, id: impl Into<hir::ItemId>) -> Option<&'gcx [Ty<'gcx>]> {
        self.type_of_item(id.into()).parameters()
    }

    /// Returns the name of the given item.
    #[inline]
    pub fn item_name_opt(self, id: impl Into<hir::ItemId>) -> Option<Ident> {
        self.hir.item(id).name()
    }

    /// Returns the span of the given item.
    #[inline]
    pub fn item_span(self, id: impl Into<hir::ItemId>) -> Span {
        self.hir.item(id).span()
    }

    /// Returns the 4-byte selector of the given item. Only accepts functions and errors.
    ///
    /// # Panics
    ///
    /// Panics if the item is not a function or error.
    pub fn function_selector(self, id: impl Into<hir::ItemId>) -> Selector {
        let id = id.into();
        assert!(
            matches!(id, hir::ItemId::Function(_) | hir::ItemId::Error(_)),
            "function_selector: invalid item {id:?}"
        );
        self.item_selector(id)[..4].try_into().unwrap()
    }

    /// Returns the 32-byte selector of the given event.
    pub fn event_selector(self, id: hir::EventId) -> B256 {
        self.item_selector(id.into())
    }

    /// Returns whether the given function, error or event has an ABI signature.
    ///
    /// Recursive structs have no ABI type, except in library functions, whose signatures name
    /// structs instead. Type checking reports them.
    pub fn has_abi_signature(self, id: impl Into<hir::ItemId>) -> bool {
        let id = id.into();
        self.signature_names_structs(id)
            || !self.item_parameter_types(id).iter().any(|ty| ty.is_recursive(self))
    }

    /// Returns whether the signature of the given item uses canonical type names, which only
    /// library functions do; events and errors use ABI types.
    fn signature_names_structs(self, id: hir::ItemId) -> bool {
        matches!(id, hir::ItemId::Function(_))
            && self.hir.item(id).contract().is_some_and(|c| self.hir.contract(c).kind.is_library())
    }

    /// Computes the [`Ty`] of the given [`hir::Type`]. Not cached.
    pub fn type_of_hir_ty(self, ty: &hir::Type<'_>) -> Ty<'gcx> {
        let kind = match ty.kind {
            hir::TypeKind::Elementary(ty) => TyKind::Elementary(ty),
            hir::TypeKind::Array(array) => {
                let elem = self.type_of_hir_ty(&array.element);
                match array.size {
                    Some(size) => match self.early_const_eval().eval_array_len(size) {
                        Ok(size) => TyKind::Array(elem, size),
                        Err(guar) => TyKind::Array(self.mk_ty_err(guar), U256::ONE),
                    },
                    None => TyKind::DynArray(elem),
                }
            }
            hir::TypeKind::Function(f) => {
                let kind = if f.visibility == Visibility::External {
                    TyFnKind::External
                } else {
                    TyFnKind::Internal
                };
                return self.mk_ty_fn(TyFn {
                    kind,
                    parameters: self.mk_item_tys(f.parameters),
                    returns: self.mk_item_tys(f.returns),
                    state_mutability: fn_state_mutability(kind, f.state_mutability),
                    function_id: None,
                    attached: false,
                });
            }
            hir::TypeKind::Mapping(mapping) => {
                let key = self.type_of_hir_ty(&mapping.key);
                let value = self.type_of_hir_ty(&mapping.value);
                TyKind::Mapping(key, value)
            }
            hir::TypeKind::Custom(item) => return self.type_of_item_simple(item, ty.span),
            hir::TypeKind::Err(guar) => return self.mk_ty_err(guar),
        };
        self.mk_ty(kind)
    }

    /// Returns the target type of the given [`hir::UsingDirective`].
    pub(crate) fn type_of_using_directive(
        self,
        using: &'gcx hir::UsingDirective<'gcx>,
    ) -> Option<Ty<'gcx>> {
        self.type_of_using_directive_cached(using as *const _ as UsingDirectiveKey)
    }

    fn type_of_item_simple(self, id: hir::ItemId, span: Span) -> Ty<'gcx> {
        match id {
            hir::ItemId::Contract(_)
            | hir::ItemId::Struct(_)
            | hir::ItemId::Enum(_)
            | hir::ItemId::Udvt(_) => self.type_of_item(id),
            _ => {
                let msg = "name has to refer to a valid user-defined type";
                self.mk_ty_err(self.dcx().emit_err(span, msg))
            }
        }
    }

    /// Returns the type of the given [`hir::Res`].
    pub fn type_of_res(self, res: hir::Res) -> Ty<'gcx> {
        match res {
            hir::Res::Item(id) => {
                let ty = self.type_of_item(id);
                if is_value_ns(id) { ty } else { self.mk_ty(TyKind::Type(ty)) }
            }
            hir::Res::Namespace(id) => self.mk_ty(TyKind::Module(id)),
            hir::Res::Builtin(builtin) => builtin.ty(self),
            hir::Res::Err(guar) => self.mk_ty_err(guar),
        }
    }

    /// Returns the visible callable signature for the given type.
    pub fn callable_signature_of_ty(self, ty: Ty<'gcx>) -> Option<CallableSignature<'gcx>> {
        match ty.kind {
            TyKind::Fn(function_ty) => Some(CallableSignature {
                parameters: function_ty.parameters,
                returns: function_ty.returns,
                param_source: self.callable_param_source_for_fn(function_ty),
            }),
            TyKind::Event(parameters, id) => Some(CallableSignature {
                parameters,
                returns: Default::default(),
                param_source: Some(CallableParamSource::Event(id)),
            }),
            TyKind::Error(parameters, id) => Some(CallableSignature {
                parameters,
                returns: Default::default(),
                param_source: Some(CallableParamSource::Error(id)),
            }),
            TyKind::Type(ty) => self.struct_constructor_signature(ty),
            TyKind::Err(_) => None,
            _ => None,
        }
    }

    /// Returns the visible callable signature for a member call candidate.
    pub fn callable_signature_of_member(
        self,
        receiver_ty: Ty<'gcx>,
        member: &members::Member<'gcx>,
    ) -> Option<CallableSignature<'gcx>> {
        let TyKind::Fn(function_ty) = member.ty.kind else { return None };
        let (parameters, skips_receiver) = if member.attached {
            let (&self_ty, parameters) = function_ty.parameters.split_first()?;
            if !receiver_ty.convert_implicit_to(self_ty, self) {
                return None;
            }
            (parameters, true)
        } else {
            (function_ty.parameters, false)
        };
        Some(CallableSignature {
            parameters,
            returns: function_ty.returns,
            param_source: function_ty
                .function_id
                .map(|id| CallableParamSource::Function { id, skips_receiver }),
        })
    }

    /// Returns the parameter names from a callable parameter source.
    pub fn callable_param_names(self, source: CallableParamSource) -> CallableParamNames {
        match source {
            CallableParamSource::Function { id, skips_receiver } => {
                let mut names = self.param_names(self.hir.function(id).parameters);
                if skips_receiver {
                    debug_assert!(!names.is_empty());
                    names.remove(0);
                }
                names
            }
            CallableParamSource::FunctionType(id) => match self.hir.variable(id).ty.kind {
                hir::TypeKind::Function(ty) => self.param_names(ty.parameters),
                _ => Default::default(),
            },
            CallableParamSource::Struct(id) => self.param_names(self.hir.strukt(id).fields),
            CallableParamSource::Event(id) => self.param_names(self.hir.event(id).parameters),
            CallableParamSource::Error(id) => self.param_names(self.hir.error(id).parameters),
            CallableParamSource::Builtin(Builtin::AbiDecode) => {
                [Some(sym::data), Some(sym::types)].into_iter().collect()
            }
            CallableParamSource::Builtin(_) => Default::default(),
        }
    }

    fn callable_param_source_for_fn(self, function_ty: &TyFn<'gcx>) -> Option<CallableParamSource> {
        function_ty.function_id.map(|id| {
            let declared_param_count = self.hir.function(id).parameters.len();
            let visible_param_count = function_ty.parameters.len();
            debug_assert!(
                declared_param_count == visible_param_count
                    || declared_param_count == visible_param_count + 1
            );
            CallableParamSource::Function {
                id,
                skips_receiver: declared_param_count == visible_param_count + 1,
            }
        })
    }

    fn struct_constructor_signature(self, ty: Ty<'gcx>) -> Option<CallableSignature<'gcx>> {
        let TyKind::Struct(id) = ty.kind else { return None };
        let parameters = self.mk_ty_iter(
            self.struct_field_types(id)
                .iter()
                .map(|&field_ty| field_ty.with_loc_if_ref(self, DataLocation::Memory)),
        );
        let returns = self.mk_ty_iter(std::iter::once(ty.with_loc(self, DataLocation::Memory)));
        Some(CallableSignature {
            parameters,
            returns,
            param_source: Some(CallableParamSource::Struct(id)),
        })
    }

    fn param_names(self, params: &[hir::VariableId]) -> CallableParamNames {
        params.iter().map(|&id| self.hir.variable(id).name.map(|i| i.name)).collect()
    }

    /// Returns the type of the given literal.
    pub fn type_of_lit(self, lit: &'gcx hir::Lit<'gcx>) -> Ty<'gcx> {
        match &lit.kind {
            solar_ast::LitKind::Str(_, s, _) => self.mk_ty_string_literal(s.as_byte_str()),
            solar_ast::LitKind::Number(int) => {
                let compatible_fixed_bytes = compatible_fixed_bytes_type(lit);
                self.mk_ty_int_literal_with_fixed_bytes(
                    false,
                    int.bit_len() as _,
                    compatible_fixed_bytes,
                )
            }
            solar_ast::LitKind::BigNumber(int) => {
                self.mk_ty_int_literal_with_fixed_bytes(false, int.bit_len() as _, None)
            }
            solar_ast::LitKind::Rational(..) => {
                // The AST validator has already reported invalid underscores.
                if !number_literal_underscore_errors(lit.symbol.as_str()).is_empty() {
                    self.mk_ty_misc_err()
                } else {
                    self.mk_ty(TyKind::RationalLiteral)
                }
            }
            solar_ast::LitKind::Address(_) => self.types.address,
            solar_ast::LitKind::Bool(_) => self.types.bool,
            &solar_ast::LitKind::Err(guar) => self.mk_ty_err(guar),
        }
    }

    pub fn members_of(
        self,
        ty: Ty<'gcx>,
        source: hir::SourceId,
        contract: Option<hir::ContractId>,
    ) -> impl Iterator<Item = members::Member<'gcx>> + 'gcx {
        let native =
            self.native_members_in_context(ty, contract).unwrap_or_else(|| self.native_members(ty));
        let attached = self.attached_functions((ty, source, contract));
        native.iter().copied().chain(attached.iter().copied())
    }

    fn native_members_in_context(
        self,
        ty: Ty<'gcx>,
        current_contract: Option<hir::ContractId>,
    ) -> Option<members::MemberList<'gcx>> {
        let current_contract = current_contract?;
        match ty.kind {
            TyKind::Type(ty) => {
                let TyKind::Contract(id) = ty.kind else { return None };
                let contract = self.hir.contract(id);
                if contract.kind.is_library()
                    || !self.hir.contract(current_contract).linearized_bases.contains(&id)
                {
                    return None;
                }
                Some(self.contract_type_members_in_context((id, current_contract)))
            }
            TyKind::Fn(f) if f.kind == TyFnKind::Internal => {
                let id = f.function_id?;
                Some(self.internal_function_members_in_context((id, current_contract)))
            }
            _ => None,
        }
    }

    pub(crate) fn for_each_user_operator(
        self,
        ty: Ty<'gcx>,
        source: hir::SourceId,
        contract: Option<hir::ContractId>,
        op: UserDefinableOperator,
        unary: bool,
        f: &mut dyn FnMut(hir::FunctionId),
    ) {
        let TyKind::Udvt(_, user_ty) = ty.peel_refs().kind else {
            return;
        };
        let ty = self.type_of_item(user_ty.into());
        let mut seen = DenseBitSet::new_empty(self.hir.function_ids().len());
        self.for_each_using_directive_for_type(ty, source, contract, &mut |using| {
            for entry in using.entries {
                if entry.operator == Some(op)
                    && let hir::UsingEntryKind::Functions(candidates) = entry.kind
                {
                    for &function_id in candidates {
                        if let TyKind::Fn(function_ty) = self.type_of_item(function_id.into()).kind
                            && function_ty.parameters.len() == if unary { 1 } else { 2 }
                            && function_ty.parameters.first().copied() == Some(ty)
                            && seen.insert(function_id)
                        {
                            f(function_id);
                        }
                    }
                }
            }
        });
    }

    fn build_attached_functions(
        self,
        ty: Ty<'gcx>,
        source: hir::SourceId,
        contract: Option<hir::ContractId>,
    ) -> Vec<members::Member<'gcx>> {
        let mut members = Vec::new();
        let mut seen = FxHashSet::default();
        self.for_each_using_directive_for_type(ty, source, contract, &mut |using| {
            for entry in using.entries {
                if entry.operator.is_some() {
                    continue;
                }
                match entry.kind {
                    hir::UsingEntryKind::Library(library) => {
                        for function in self.hir.contract(library).functions() {
                            let f = self.hir.function(function);
                            if !f.is_ordinary()
                                || f.parameters.is_empty()
                                || f.visibility == Visibility::Private
                            {
                                continue;
                            }
                            self.add_attached_function(ty, function, None, &mut seen, &mut members);
                        }
                    }
                    hir::UsingEntryKind::Functions(functions) => {
                        for &function in functions {
                            let Some(name) =
                                entry.name.or_else(|| self.item_name_opt(function).map(|n| n.name))
                            else {
                                continue;
                            };
                            self.add_attached_function(
                                ty,
                                function,
                                Some(name),
                                &mut seen,
                                &mut members,
                            );
                        }
                    }
                    hir::UsingEntryKind::Err(_) => {}
                }
            }
        });
        members
    }

    fn add_attached_function(
        self,
        ty: Ty<'gcx>,
        function: hir::FunctionId,
        name: Option<Symbol>,
        seen: &mut FxHashSet<(Symbol, hir::FunctionId)>,
        members: &mut Vec<members::Member<'gcx>>,
    ) {
        let fn_ty = self.attached_function_ty(function);
        if let TyKind::Fn(function_ty) = fn_ty.kind
            && let Some(&self_ty) = function_ty.parameters.first()
            && ty.convert_implicit_to(self_ty, self)
            && let Some(name) = name.or_else(|| self.item_name_opt(function).map(|n| n.name))
            && seen.insert((name, function))
        {
            members.push(members::Member::with_attached_function(name, fn_ty, function));
        }
    }

    fn for_each_using_directive_for_type(
        self,
        ty: Ty<'gcx>,
        source: hir::SourceId,
        contract: Option<hir::ContractId>,
        f: &mut dyn FnMut(&'gcx hir::UsingDirective<'gcx>),
    ) {
        let mut check = |usings: &'gcx [hir::UsingDirective<'gcx>], only_global: bool| {
            for using in usings {
                if self.using_directive_applies(using, ty, only_global) {
                    f(using);
                }
            }
        };

        if let Some(contract) = contract {
            check(self.hir.contract(contract).usings, false);
        }
        check(self.hir.source(source).usings, false);

        if let Some(type_source) = ty.item_source(self)
            && type_source != source
        {
            check(self.hir.source(type_source).usings, true);
        }
    }

    fn using_directive_applies(
        self,
        using: &'gcx hir::UsingDirective<'gcx>,
        ty: Ty<'gcx>,
        only_global: bool,
    ) -> bool {
        if only_global && !(using.global && using.ty.is_some()) {
            return false;
        }
        let Some(using_ty) = self.type_of_using_directive(using) else {
            // For `*`.
            return true;
        };
        let loc = ty.loc().unwrap_or(DataLocation::Storage);
        using_directive_ty_matches(ty, using_ty.with_loc_if_ref(self, loc))
    }

    /// Resolves a virtual function in the context of the most-derived contract.
    pub fn resolve_virtual_function(
        self,
        contract: hir::ContractId,
        function: hir::FunctionId,
    ) -> hir::FunctionId {
        let f = self.hir.function(function);
        if !f.virtual_ || f.contract == Some(contract) {
            return function;
        }
        self.virtual_function_target((contract, function))
    }

    /// Resolves virtual dispatch for an unqualified modifier while preserving an explicitly
    /// qualified target.
    pub fn resolve_modifier_target(
        self,
        contract: hir::ContractId,
        modifier: &hir::Modifier<'_>,
    ) -> Option<hir::FunctionId> {
        let hir::ItemId::Function(function) = modifier.id else {
            return None;
        };
        if modifier.qualified {
            return Some(function);
        }
        Some(self.resolve_virtual_function(contract, function))
    }
    /// Returns whether `function` transitively overrides `base`.
    pub(crate) fn function_overrides(
        self,
        function: hir::FunctionId,
        base: hir::FunctionId,
    ) -> bool {
        self.base_override_items(function.into()).iter().any(|item| {
            let hir::ItemId::Function(overridden) = item else { return false };
            *overridden == base || self.function_overrides(*overridden, base)
        })
    }

    /// Resolves a `super` function call in the context of the most-derived contract.
    pub fn resolve_super_function(
        self,
        contract: hir::ContractId,
        defining_contract: hir::ContractId,
        function: hir::FunctionId,
    ) -> hir::FunctionId {
        self.super_function_target((contract, defining_contract, function))
    }

    /// Resolves an internal call of `function` through `callee` in the context of the
    /// most-derived contract.
    pub fn resolve_call_target(
        self,
        contract: hir::ContractId,
        callee: &hir::Expr<'_>,
        function: hir::FunctionId,
    ) -> hir::FunctionId {
        self.dispatch_call(contract, function, self.call_dispatch(callee))
    }

    /// Returns how an internal call through `callee` resolves.
    ///
    /// `super` calls resolve to the next base, calls qualified with a contract name are static,
    /// and other calls are virtual.
    pub fn call_dispatch(self, callee: &hir::Expr<'_>) -> CallDispatch {
        if let hir::ExprKind::Member(base, _) = callee.kind
            && let Some(TyKind::Type(ty)) = self.type_of_expr(base.id).map(|ty| ty.kind)
        {
            return match ty.kind {
                TyKind::Contract(_) => CallDispatch::Static,
                TyKind::Super(defining_contract) => CallDispatch::Super(defining_contract),
                _ => CallDispatch::Virtual,
            };
        }
        CallDispatch::Virtual
    }

    /// Resolves an internal call of `function` with `dispatch` in the context of the
    /// most-derived contract.
    pub fn dispatch_call(
        self,
        contract: hir::ContractId,
        function: hir::FunctionId,
        dispatch: CallDispatch,
    ) -> hir::FunctionId {
        match dispatch {
            CallDispatch::Static => function,
            CallDispatch::Virtual => self.resolve_virtual_function(contract, function),
            CallDispatch::Super(defining_contract) => {
                self.resolve_super_function(contract, defining_contract, function)
            }
        }
    }

    /// Returns the function an internal call through `callee` runs, resolved in the context of
    /// the most-derived contract, or `None` if `callee` is not an internal function.
    pub fn internal_call_target(
        self,
        contract: Option<hir::ContractId>,
        callee: &hir::Expr<'_>,
    ) -> Option<hir::FunctionId> {
        let TyKind::Fn(ty) = self.type_of_expr(callee.id)?.kind else { return None };
        if !ty.is_internal() {
            return None;
        }
        let function = ty.function_id.or_else(|| self.resolved_function(callee))?;
        Some(match contract {
            Some(contract) => self.resolve_call_target(contract, callee, function),
            None => function,
        })
    }

    /// Returns all events included in the external interface of the given contract.
    pub fn interface_events(self, id: hir::ContractId) -> DenseBitSet<hir::EventId> {
        let items = self.interface_items(id);
        let mut events = DenseBitSet::new_empty(self.hir.event_ids().len());
        for item in self.hir.contract_item_ids(id) {
            if let hir::ItemId::Event(event) = item {
                events.insert(event);
            }
        }
        for event in items.creation.events.iter().chain(items.deployed.events.iter()) {
            events.insert(event);
        }
        events
    }

    /// Returns all errors included in the external interface of the given contract.
    pub fn interface_errors(self, id: hir::ContractId) -> DenseBitSet<hir::ErrorId> {
        let items = self.interface_items(id);
        let mut errors = DenseBitSet::new_empty(self.hir.error_ids().len());
        for item in self.hir.contract_item_ids(id) {
            if let hir::ItemId::Error(error) = item {
                errors.insert(error);
            }
        }
        for error in items.creation.errors.iter().chain(items.deployed.errors.iter()) {
            errors.insert(error);
        }
        errors
    }

    /// Returns the functions reachable during contract creation or at runtime.
    pub fn contract_reachable_functions(self, id: hir::ContractId) -> DenseBitSet<hir::FunctionId> {
        if self.sess.opts.unstable.codegen_all_functions {
            return self.all_contract_reachable_functions(id).clone();
        }
        let items = self.interface_items(id);
        let mut functions = DenseBitSet::new_empty(self.hir.function_ids().len());
        for function in items.creation.functions.iter().chain(items.deployed.functions.iter()) {
            functions.insert(function);
        }
        functions
    }

    /// Returns the functions that function values of the given contract can reach, which solc
    /// calls its internal dispatch targets: those that code generation dispatches to, and those a
    /// call names in parentheses.
    ///
    /// Creation code reaches a subset of what the runtime code reaches.
    pub fn contract_internal_dispatch_targets(
        self,
        id: hir::ContractId,
    ) -> DenseBitSet<hir::FunctionId> {
        let items = self.interface_items(id);
        let mut targets = items.deployed.internal_dispatch_targets.clone();
        for &function in
            items.creation.parenthesized_targets.iter().chain(&items.deployed.parenthesized_targets)
        {
            targets.insert(function);
        }
        targets
    }

    /// Returns the contracts whose bytecode is referenced by the given contract.
    pub fn contract_bytecode_dependencies(
        self,
        id: hir::ContractId,
    ) -> DenseBitSet<hir::ContractId> {
        if self.sess.opts.unstable.codegen_all_functions {
            return self.all_contract_bytecode_dependencies(id).clone();
        }
        let items = self.interface_items(id);
        let mut dependencies = DenseBitSet::new_empty(self.hir.contract_ids().len());
        for dependency in items
            .creation
            .bytecode_dependencies
            .iter()
            .chain(items.deployed.bytecode_dependencies.iter())
        {
            dependencies.insert(dependency);
        }
        dependencies
    }

    /// Builds the error for a literal at `span` that is too large for any integer type.
    pub(crate) fn literal_too_large_err(self, span: Span) -> DiagBuilder<'gcx, ErrorGuaranteed> {
        self.dcx().err_at(span, EvalErrorKind::LiteralTooLarge.msg())
    }

    /// Builds the error for a builtin binary operator that does not apply to its operands.
    pub(crate) fn binop_err(
        self,
        op: hir::BinOp,
        (lhs_span, lhs): (Span, Ty<'gcx>),
        (rhs_span, rhs): (Span, Ty<'gcx>),
        assign: bool,
    ) -> DiagBuilder<'gcx, ErrorGuaranteed> {
        let (lhs, rhs) = (lhs.display(self).to_string(), rhs.display(self).to_string());
        let msg = format!("cannot apply builtin operator `{op}` to `{lhs}` and `{rhs}`");
        let code = if assign { error_code!(7366) } else { error_code!(2271) };
        self.dcx()
            .err_code_at(op.span, code, msg)
            .span_label(lhs_span, lhs)
            .span_label(rhs_span, rhs)
    }
}

fn using_directive_ty_matches(ty: Ty<'_>, using_ty: Ty<'_>) -> bool {
    if ty == using_ty {
        return true;
    }
    // HACK: allow attached functions to be called on function declarations. Function type equality
    // also checks declaration IDs, so this is a quick way to make it work for now.
    if let (TyKind::Fn(a), TyKind::Fn(b)) = (ty.kind, using_ty.kind) {
        return a.kind == b.kind
            && a.parameters == b.parameters
            && a.returns == b.returns
            && a.state_mutability == b.state_mutability
            && a.attached == b.attached;
    }
    false
}

fn compatible_fixed_bytes_type(lit: &hir::Lit<'_>) -> Option<TypeSize> {
    let solar_ast::LitKind::Number(int) = lit.kind else { return None };
    if int.is_zero() {
        return Some(TypeSize::ZERO);
    }

    let hex = lit.symbol.as_str().strip_prefix("0x")?;
    let digit_count = hex.bytes().filter(|&b| b != b'_').count();
    if digit_count % 2 == 0 {
        TypeSize::try_new_fb_bytes((digit_count / 2).try_into().ok()?)
    } else {
        None
    }
}

fn fn_state_mutability(kind: TyFnKind, state_mutability: StateMutability) -> StateMutability {
    if kind == TyFnKind::Internal && state_mutability == StateMutability::Payable {
        StateMutability::NonPayable
    } else {
        state_mutability
    }
}

/// Defines cached queries on [`Gcx`].
///
/// The key type picks the cache that stores the values; see [`caches::QueryKey`]. Values must be
/// `Copy`, and values in the bump arena never drop, so a value that owns heap memory, such as a
/// hash map, belongs in its own `OnceLock` field on [`GlobalCtxt`] instead.
macro_rules! cached {
    ($($(#[$attr:meta])* $vis:vis fn $name:ident($gcx:ident: _, $key:ident : $key_type:ty) -> $value:ty $imp:block)*) => {
        #[derive(Default)]
        struct Cache<'gcx> {
            $(
                $name: caches::CacheFor<$key_type, $value>,
            )*
        }

        impl<'gcx> Gcx<'gcx> {
            $(
                $(#[$attr])*
                $vis fn $name(self, $key: $key_type) -> $value {
                    #[cfg(false)]
                    let _guard = log_cache_query(stringify!($name), &$key);
                    #[cfg(false)]
                    let mut hit = true;
                    let r = caches::QueryCache::get_or_insert(&self.cache.$name, &self.hir, $key, || {
                        #[cfg(false)]
                        {
                            hit = false;
                        }
                        let $gcx = self;
                        $imp
                    });
                    #[cfg(false)]
                    log_cache_query_result(&r, hit);
                    r
                }
            )*
        }
    };
}

cached! {
/// Returns the ABI of the given contract.
pub fn contract_abi(gcx: _, id: hir::ContractId) -> &'gcx [alloy_json_abi::AbiItem<'gcx>] {
    gcx.cached_arena().alloc_slice_fill_iter(gcx.build_contract_abi(id))
}

/// Returns the type of the given function when a `using for` directive attaches it to a type.
fn attached_function_ty(gcx: _, id: hir::FunctionId) -> Ty<'gcx> {
    let function = gcx.hir.function(id);
    let fn_ty = gcx.type_of_item(id.into());
    if function.contract.is_some_and(|id| gcx.hir.contract(id).kind.is_library())
        && function.visibility >= Visibility::Public
    {
        fn_ty.as_externally_callable_function(true, gcx)
    } else {
        fn_ty
    }
    .as_attached_function(gcx)
}

/// Returns the JSON ABI of the given function, which does not depend on the contract that
/// inherits it.
pub(crate) fn function_abi_item(gcx: _, id: hir::FunctionId) -> &'gcx alloy_json_abi::Function {
    gcx.cached_arena().alloc(gcx.function_abi(id))
}

/// Returns the JSON ABI of the given event.
pub(crate) fn event_abi_item(gcx: _, id: hir::EventId) -> &'gcx alloy_json_abi::Event {
    gcx.cached_arena().alloc(gcx.event_abi(id))
}

/// Returns the JSON ABI of the given error.
pub(crate) fn error_abi_item(gcx: _, id: hir::ErrorId) -> &'gcx alloy_json_abi::Error {
    gcx.cached_arena().alloc(gcx.error_abi(id))
}

/// Returns the developer documentation for the given contract.
pub fn dev_documentation(gcx: _, id: hir::ContractId) -> &'gcx crate::output::Documentation {
    gcx.cached_arena().alloc(gcx.build_dev_documentation(id))
}

/// Returns the user documentation for the given contract.
pub fn user_documentation(gcx: _, id: hir::ContractId) -> &'gcx crate::output::Documentation {
    gcx.cached_arena().alloc(gcx.build_user_documentation(id))
}

fn virtual_function_target(
    gcx: _,
    key: (hir::ContractId, hir::FunctionId)
) -> hir::FunctionId {
    let (contract, function) = key;
    debug_assert!(gcx.hir.function(function).virtual_);
    let name = gcx.hir.function(function).name.map(|name| name.name);
    for &base in gcx.hir.contract(contract).linearized_bases {
        for candidate in gcx.hir.contract(base).functions() {
            // Compare names first; `function_overrides` is much slower.
            if candidate == function
                || (gcx.hir.function(candidate).name.map(|name| name.name) == name
                    && gcx.function_overrides(candidate, function))
            {
                return candidate;
            }
        }
    }
    function
}

fn super_function_target(
    gcx: _,
    key: (hir::ContractId, hir::ContractId, hir::FunctionId)
) -> hir::FunctionId {
    let (contract, defining_contract, function) = key;
    let item = hir::ItemId::from(function);
    let name = gcx.item_name(item).name;
    let parameters = gcx.item_parameter_types(item);
    let bases = gcx
        .hir
        .contract(contract)
        .linearized_bases
        .iter()
        .skip_while(|&&base| base != defining_contract)
        .skip(1);
    for &base in bases {
        for candidate in gcx.hir.contract(base).functions() {
            let candidate_function = gcx.hir.function(candidate);
            if candidate_function.is_ordinary()
                && candidate_function.visibility > hir::Visibility::Private
                && candidate_function.visibility != hir::Visibility::External
                && candidate_function.body.is_some()
                && gcx.item_name(candidate).name == name
                && gcx.item_parameter_types(candidate) == parameters
            {
                return candidate;
            }
        }
    }
    function
}

fn interface_items(gcx: _, id: hir::ContractId) -> &'gcx call_graph::InterfaceItems {
    assert!(gcx.has_typeck_results(), "interface items require type checking");
    gcx.cached_arena().alloc(call_graph::interface_items(gcx, id))
}

/// Returns what the body of the given function reaches, before a contract resolves the overrides
/// its calls dispatch to.
fn function_call_ops(gcx: _, id: hir::FunctionId) -> &'gcx [call_graph::CallOp] {
    assert!(gcx.has_typeck_results(), "call operations require type checking");
    gcx.cached_arena().alloc_slice_fill_iter(call_graph::record_function(gcx, id))
}

/// Returns what the initializer of the given variable reaches, before a contract resolves the
/// overrides its calls dispatch to.
fn initializer_call_ops(gcx: _, id: hir::VariableId) -> &'gcx [call_graph::CallOp] {
    assert!(gcx.has_typeck_results(), "call operations require type checking");
    gcx.cached_arena().alloc_slice_fill_iter(call_graph::record_initializer(gcx, id))
}

fn all_contract_items(gcx: _, id: hir::ContractId) -> &'gcx call_graph::ReferencedItems {
    assert!(gcx.has_typeck_results(), "contract items require type checking");
    gcx.cached_arena().alloc(call_graph::all_items(gcx, id))
}

fn all_contract_bytecode_dependencies(
    gcx: _,
    id: hir::ContractId
) -> &'gcx DenseBitSet<hir::ContractId> {
    assert!(gcx.has_typeck_results(), "contract dependencies require type checking");
    &gcx.all_contract_items(id).bytecode_dependencies
}

fn all_contract_reachable_functions(
    gcx: _,
    id: hir::ContractId
) -> &'gcx DenseBitSet<hir::FunctionId> {
    assert!(gcx.has_typeck_results(), "contract functions require type checking");
    &gcx.all_contract_items(id).functions
}

/// Returns the [ERC-165] interface ID of the given contract.
///
/// This is the XOR of the selectors of all function selectors in the interface.
///
/// The solc implementation excludes inheritance: <https://github.com/argotorg/solidity/blob/ad2644c52b3afbe80801322c5fe44edb59383500/libsolidity/ast/AST.cpp#L310-L316>
///
/// See [ERC-165] for more details.
///
/// [ERC-165]: https://eips.ethereum.org/EIPS/eip-165
pub fn interface_id(gcx: _, id: hir::ContractId) -> Selector {
    assert!(!gcx.hir.contract(id).can_be_deployed(), "{id:?} is deployable");
    let selectors = gcx.interface_functions(id).own().iter().map(|f| f.selector);
    selectors.fold(Selector::ZERO, std::ops::BitXor::bitxor)
}

/// Returns all the exported functions of the given contract.
///
/// The contract doesn't have to be an interface.
pub fn interface_functions(gcx: _, id: hir::ContractId) -> InterfaceFunctions<'gcx> {
    let c = gcx.hir.contract(id);
    let mut signatures_seen = FxHashSet::default();
    let mut hash_collisions = FxHashMap::default();
    let functions = c.linearized_bases.iter().flat_map(|&base| {
        let b = gcx.hir.contract(base);
        b.functions().filter(|&f| gcx.hir.function(f).is_part_of_external_interface())
    }).filter_map(|f_id| {
        let f = gcx.hir.function(f_id);
        let in_library = f.contract.is_some_and(|id| gcx.hir.contract(id).kind.is_library());
        let ty = match gcx.valid_interface_function_ty(f_id) {
            Some(ty) if in_library == c.kind.is_library() => ty,
            _ => interface_function_ty_checked(gcx, c, f_id)?,
        };

        // Virtual functions or ones with the same function parameter types are checked separately,
        // skip them here to avoid reporting them as selector hash collision errors below.
        let hash = gcx.item_selector(f_id.into());
        let selector: Selector = hash[..4].try_into().unwrap();
        if !signatures_seen.insert(hash) {
            return None;
        }

        // Check for selector hash collisions.
        if let Some(prev) = hash_collisions.insert(selector, f_id) {
            let f2 = gcx.hir.function(prev);
            let msg = "function signature hash collision";
            let full_note = format!(
                "the function signatures `{}` and `{}` produce the same 4-byte selector `{selector}`",
                gcx.item_signature(f_id.into()),
                gcx.item_signature(prev.into()),
            );
            gcx.dcx()
                .err_at(c.name.span, msg)
                .span_note(f.span, "first function")
                .span_note(f2.span, "second function")
                .note(full_note)
                .emit();
        }

        Some(InterfaceFunction { selector, id: f_id, ty })
    });
    let functions = gcx.bump().alloc_from_iter(functions);
    trace!("{}.interfaceFunctions.len() = {}", gcx.contract_fully_qualified_name(id), functions.len());
    let inheritance_start = functions.partition_point(|f| gcx.hir.function(f.id).contract == Some(id));
    InterfaceFunctions { functions, inheritance_start }
}


/// Returns the externally callable type of an interface function if all of its parameter and
/// return types are valid interface types, without emitting errors.
///
/// The result does not depend on the contract that inherits the function, so
/// `interface_functions` reuses it across contracts and checks again only to report errors.
fn valid_interface_function_ty(gcx: _, id: hir::FunctionId) -> Option<Ty<'gcx>> {
    let f = gcx.hir.function(id);
    let in_library = f.contract.is_some_and(|id| gcx.hir.contract(id).kind.is_library());
    let ty = external_interface_function_ty(gcx, id);
    let TyKind::Fn(ty_f) = ty.kind else { unreachable!() };
    f.variables().zip(ty_f.tys()).all(|(_, ty)| {
        let library_storage = in_library && ty.data_stored_in(DataLocation::Storage);
        ty.error_reported().is_ok() && ty.interface_type_error(library_storage, gcx).is_none()
    }).then_some(ty)
}

pub(crate) fn base_override_functions(
    gcx: _,
    proxy: crate::typeck::override_checker::OverrideProxy
) -> &'gcx [crate::typeck::override_checker::OverrideProxy] {
    crate::typeck::override_checker::base_override_functions(gcx, proxy)
}

/// Returns the base declarations overridden by a function, modifier, or public variable.
pub fn base_override_items(gcx: _, item: hir::ItemId) -> &'gcx [hir::ItemId] {
    let proxy = match item {
        hir::ItemId::Function(id) => OverrideProxy::Function(id),
        hir::ItemId::Variable(id) if gcx.hir.variable(id).getter.is_some() => {
            OverrideProxy::Variable(id)
        }
        _ => return &[],
    };
    gcx.bump().alloc_from_iter(gcx.base_override_functions(proxy).iter().map(|base| match base {
        OverrideProxy::Function(id) => hir::ItemId::Function(*id),
        OverrideProxy::Variable(id) => hir::ItemId::Variable(*id),
    }))
}

pub(crate) fn natspec_resolution(
    gcx: _,
    item: hir::ItemId
) -> crate::natspec::ResolvedNatSpec<'gcx> {
    crate::natspec::resolve_item(gcx, item)
}

/// Returns the validated and resolved NatSpec view for an item.
///
/// Parameter and return documentation is aligned by position with the current item, including
/// through explicit `@inheritdoc` chains. For a public state variable, positions correspond to its
/// compiler-generated getter. Other variables have no positional documentation.
pub fn natspec_view(gcx: _, item: hir::ItemId) -> NatSpecView<'gcx> {
    crate::natspec::resolve_view(gcx, item)
}

/// Resolves a contract name, or a path such as `M.Base` through an import namespace, within a
/// source's scope for NatSpec `@inheritdoc`.
pub(crate) fn natspec_contract_in_source(
    gcx: _,
    key: NatSpecContractKey
) -> Option<hir::ContractId> {
    let (name, source_id) = key;
    let segments = name
        .as_str()
        .split('.')
        .map(|segment| Ident::with_dummy_span(Symbol::intern(segment)))
        .collect::<SmallVec<[_; 2]>>();
    let resolutions = gcx.source_path_resolutions(&segments, source_id, None)?;
    resolutions.last()?.iter().find_map(|res| match res {
        hir::Res::Item(hir::ItemId::Contract(id)) => Some(*id),
        _ => None,
    })
}

/// Returns the ABI signature of the given item. Only accepts functions, errors, and events.
pub fn item_signature(gcx: _, id: hir::ItemId) -> &'gcx str {
    let name = gcx.item_name(id);
    let tys = gcx.item_parameter_types(id);
    let in_library = gcx.signature_names_structs(id);
    gcx.bump().alloc_str(&gcx.mk_abi_signature(name.as_str(), tys.iter().copied(), in_library))
}

pub(crate) fn item_selector(gcx: _, id: hir::ItemId) -> B256 {
    keccak256(gcx.item_signature(id))
}

/// Returns the type of the given builtin.
pub fn type_of_builtin(gcx: _, builtin: Builtin) -> Ty<'gcx> {
    builtin.ty_impl(gcx)
}

fn type_of_using_directive_cached(gcx: _, key: UsingDirectiveKey) -> Option<Ty<'gcx>> {
    // HIR nodes are arena-allocated for the lifetime of `GlobalCtxt`.
    let using = unsafe { &*(key as *const hir::UsingDirective<'gcx>) };
    using.ty.as_ref().map(|ty| gcx.type_of_hir_ty(ty))
}

/// Returns the type of the given item.
pub fn type_of_item(gcx: _, id: hir::ItemId) -> Ty<'gcx> {
    let kind = match id {
        hir::ItemId::Contract(id) => TyKind::Contract(id),
        hir::ItemId::Function(id) => {
            let f = gcx.hir.function(id);
            return gcx.mk_ty_fn(TyFn {
                kind: TyFnKind::Internal,
                parameters: gcx.mk_item_tys(f.parameters),
                returns: gcx.mk_item_tys(f.returns),
                state_mutability: fn_state_mutability(TyFnKind::Internal, f.state_mutability),
                function_id: Some(id),
                attached: false,
            });
        }
        hir::ItemId::Variable(id) => {
            let var = gcx.hir.variable(id);
            let ty = gcx.type_of_hir_ty(&var.ty);
            return var_type(gcx, var, ty);
        }
        hir::ItemId::Struct(id) => TyKind::Struct(id),
        hir::ItemId::Enum(id) => TyKind::Enum(id),
        hir::ItemId::Udvt(id) => {
            let udvt = gcx.hir.udvt(id);
            if udvt.ty.kind.is_elementary()
                && let ty = gcx.type_of_hir_ty(&udvt.ty)
                && ty.is_value_type()
            {
                TyKind::Udvt(ty, id)
            } else {
                let msg = "the underlying type of UDVTs must be an elementary value type";
                return gcx.mk_ty_err(gcx.dcx().emit_err(udvt.ty.span, msg));
            }
        }
        hir::ItemId::Error(id) => {
            TyKind::Error(gcx.mk_item_tys(gcx.hir.error(id).parameters), id)
        }
        hir::ItemId::Event(id) => {
            TyKind::Event(gcx.mk_item_tys(gcx.hir.event(id).parameters), id)
        }
    };
    gcx.mk_ty(kind)
}

/// Returns the types of the fields of the given struct.
pub fn struct_field_types(gcx: _, id: hir::StructId) -> &'gcx [Ty<'gcx>] {
    gcx.mk_item_tys(gcx.hir.strukt(id).fields)
}

/// Returns the recursiveness of the given struct.
pub fn struct_recursiveness(gcx: _, id: hir::StructId) -> Recursiveness {
    let chains = gcx.struct_chains(())[id];
    // A direct cycle makes the struct infinitely sized even when an indirect cycle also exists.
    // Report at `id` so that each struct reports at most once.
    let (code, msg) = match chains.direct_depth {
        None => (error_code!(2046), "recursive struct definition"),
        Some(depth) if depth >= 256 => (error_code!(5651), "struct is too deeply nested"),
        Some(_) if chains.reaches_cycle => return Recursiveness::Recursive,
        Some(_) => return Recursiveness::None,
    };
    Recursiveness::Infinite(gcx.dcx().emit_err_code(gcx.item_span(id), code, msg))
}

/// Returns the strongly connected component of the given struct in the graph of structs that hold
/// structs in storage. Structs on one cycle share a component.
pub fn struct_component(gcx: _, id: hir::StructId) -> usize {
    gcx.struct_chains(())[id].component
}

/// Returns the reference chains of every struct.
fn struct_chains(gcx: _, key: ()) -> &'gcx IndexSlice<hir::StructId, [StructChains]> {
    type Edges = IndexVec<hir::StructId, SmallVec<[hir::StructId; 2]>>;

    /// Returns the number of structs in the longest chain of references from each struct, or
    /// `None` if the struct reaches a cycle, and the component of each struct.
    fn chain_depths(
        edges: &Edges,
    ) -> (IndexVec<hir::StructId, Option<u32>>, IndexVec<hir::StructId, usize>) {
        let mut depths = IndexVec::from_vec(vec![None; edges.len()]);
        let mut components = IndexVec::from_vec(vec![0; edges.len()]);
        // Components come in reverse topological order, so referenced structs come first.
        for (component, scc) in
            graph::sccs(edges.len(), |id: hir::StructId| edges[id].iter().copied()).iter().enumerate()
        {
            for &id in scc {
                components[id] = component;
            }
            let id = scc[0];
            if scc.len() == 1 && !edges[id].contains(&id) {
                depths[id] =
                    edges[id].iter().try_fold(1, |max, &other| Some(max.max(depths[other]? + 1)));
            }
        }
        (depths, components)
    }

    let len = gcx.hir.strukt_ids().len();
    let (mut direct, mut any) = (Edges::with_capacity(len), Edges::with_capacity(len));
    for id in gcx.hir.strukt_ids() {
        let (mut direct_refs, mut any_refs) = (SmallVec::new(), SmallVec::new());
        for &field_id in gcx.hir.strukt(id).fields {
            let ty = &gcx.hir.variable(field_id).ty;
            visit_stored_structs(ty, false, &mut |other, dynamic| {
                // Direct references skip only fixed-size arrays.
                if !dynamic {
                    direct_refs.push(other);
                }
                any_refs.push(other);
            });
        }
        direct.push(direct_refs);
        any.push(any_refs);
    }
    let (direct_depths, _) = chain_depths(&direct);
    let (any_depths, components) = chain_depths(&any);
    let chains = direct_depths.into_iter().zip(any_depths).zip(components).map(
        |((direct, any), component)| StructChains {
            direct_depth: direct,
            reaches_cycle: any.is_none(),
            component,
        },
    );
    IndexSlice::from_slice(gcx.bump().alloc_from_iter(chains))
}

/// Returns the position of each source in the order solc parses them, like `CompilerStack::parse`:
/// the given sources by name, then the sources its import callback loads, each source's new
/// imports by name as the source is parsed.
pub(crate) fn source_parse_order(gcx: _, key: ()) -> &'gcx IndexSlice<hir::SourceId, [usize]> {
    let by_name = |&id: &hir::SourceId| gcx.hir.source(id).file.name.source_unit_name_key();
    let mut queue =
        gcx.hir.source_ids().filter(|&id| !gcx.hir.source(id).imported).collect::<Vec<_>>();
    queue.sort_by_cached_key(by_name);
    let mut seen = queue.iter().copied().collect::<FxHashSet<_>>();
    let mut i = 0;
    while let Some(&id) = queue.get(i) {
        i += 1;
        let mut new =
            gcx.hir.source(id).imports.iter().map(|&(_, import)| import).collect::<Vec<_>>();
        new.retain(|&import| seen.insert(import));
        new.sort_by_cached_key(by_name);
        queue.extend(new);
    }
    let mut order = IndexVec::from_vec(vec![usize::MAX; gcx.hir.sources().len()]);
    for (position, id) in queue.into_iter().enumerate() {
        order[id] = position;
    }
    IndexSlice::from_slice(gcx.bump().alloc_slice_copy(order.as_raw_slice()))
}

/// Returns the size of the given struct's ABI encoding, or `None` if it is dynamically encoded.
///
/// A struct on any cycle is dynamically encoded, so the recursion ends on infinite structs too.
pub fn struct_abi_static_size(gcx: _, id: hir::StructId) -> Option<U256> {
    if gcx.struct_recursiveness(id).is_recursive() {
        return None;
    }
    gcx.struct_field_types(id)
        .iter()
        .try_fold(U256::ZERO, |size, ty| Some(size.saturating_add(ty.abi_static_size(gcx)?)))
}

fn native_members(gcx: _, ty: Ty<'gcx>) -> members::MemberList<'gcx> {
    members::native_members(gcx, ty)
}

fn contract_type_members_in_context(
    gcx: _,
    key: (hir::ContractId, hir::ContractId)
) -> members::MemberList<'gcx> {
    let (id, current_contract) = key;
    members::contract_type_members_in_context(gcx, id, current_contract)
}

fn internal_function_members_in_context(
    gcx: _,
    key: (hir::FunctionId, hir::ContractId)
) -> members::MemberList<'gcx> {
    let (id, current_contract) = key;
    gcx.bump().alloc_vec(members::internal_function_members_in_context(gcx, id, current_contract))
}

/// Returns the functions attached to a type by the `using ... for` directives in scope.
fn attached_functions(
    gcx: _,
    key: (Ty<'gcx>, hir::SourceId, Option<hir::ContractId>)
) -> members::MemberList<'gcx> {
    let (ty, source, contract) = key;
    gcx.bump().alloc_vec(gcx.build_attached_functions(ty, source, contract))
}

/// Reports a literal operand at `span` that is too large for any integer type, next to a typed
/// operand.
///
/// The type checker and the constant evaluator both find these, so they share one report.
pub(crate) fn literal_too_large(gcx: _, span: Span) -> ErrorGuaranteed {
    gcx.literal_too_large_err(span)
        .note("the other operand is typed, so the literal must fit an integer type")
        .emit()
}

} // cached!

// DO NOT ADD `impl Gcx` HERE. ADD FUNCTIONS IN THE IMPL BLOCK ABOVE.

/// Returns the external type of an interface function, or emits the errors that its parameter
/// and return types have as interface types.
fn interface_function_ty_checked<'gcx>(
    gcx: Gcx<'gcx>,
    c: &hir::Contract<'gcx>,
    f_id: hir::FunctionId,
) -> Option<Ty<'gcx>> {
    let f = gcx.hir.function(f_id);
    let ty = external_interface_function_ty(gcx, f_id);
    let TyKind::Fn(ty_f) = ty.kind else { unreachable!() };
    let mut result = Ok(());
    for (var_id, ty) in f.variables().zip(ty_f.tys()) {
        if let Err(guar) = ty.error_reported() {
            result = Err(guar);
            continue;
        }
        let library_storage = c.kind.is_library() && ty.data_stored_in(DataLocation::Storage);
        if let Some(subject) = ty.interface_type_error(library_storage, gcx) {
            let kind = f.description();
            let msg = format!("{subject} cannot be parameter or return types of public {kind}s");
            let span = gcx.hir.variable(var_id).ty.span;
            let mut diag = gcx.dcx().err(msg).code(error_code!(4103)).span(span);
            if c.kind.is_library() && subject == "recursive types" {
                diag = diag.help("pass recursive structs to libraries as storage pointers");
            }
            result = Err(diag.emit());
        }
    }
    if result.is_err() {
        return None;
    }
    Some(ty)
}

/// Returns the externally callable type of an interface function.
fn external_interface_function_ty(gcx: Gcx<'_>, f_id: hir::FunctionId) -> Ty<'_> {
    let f = gcx.hir.function(f_id);
    let TyKind::Fn(fn_ty) = gcx.type_of_item(f_id.into()).kind else { unreachable!() };
    gcx.mk_ty_fn(TyFn {
        kind: TyFnKind::External,
        parameters: fn_ty.parameters,
        returns: fn_ty.returns,
        state_mutability: f.state_mutability,
        function_id: fn_ty.function_id,
        attached: false,
    })
    .as_externally_callable_function(false, gcx)
}

fn var_type<'gcx>(gcx: Gcx<'gcx>, var: &'gcx hir::Variable<'gcx>, ty: Ty<'gcx>) -> Ty<'gcx> {
    use hir::DataLocation::*;

    // https://github.com/argotorg/solidity/blob/48d40d5eaf97c835cf55896a7a161eedc57c57f9/libsolidity/ast/AST.cpp#L820
    let mut has_reference_or_mapping_type_slot = None;
    let mut has_reference_or_mapping_type = || {
        *has_reference_or_mapping_type_slot
            .get_or_insert_with(|| ty.has_reference_or_mapping_type(gcx))
    };

    let mut func_vis = None;
    let mut locs;
    let allowed: &[_] = if var.is_state_variable() {
        &[None, Some(Transient)]
    } else if !has_reference_or_mapping_type() || var.is_event_or_error_parameter() {
        &[None]
    } else if var.is_try_catch_parameter() {
        // A `try` clause parameter is declared in the `TryCatchClause`'s own scope, not in the
        // enclosing callable's, so the enclosing function's kind and visibility do not widen
        // its locations: the decoder always writes the value into a fresh memory object.
        &[Some(Memory)]
    } else if let hir::VarKind::FunctionTyParam(vis) | hir::VarKind::FunctionTyReturn(vis) =
        var.kind
    {
        // The locations of a function type parameter depend on the visibility of the function
        // type, not of the enclosing function.
        // Reference: <https://github.com/argotorg/solidity/blob/v0.8.37/libsolidity/ast/AST.cpp#L831-L841>
        if vis == hir::Visibility::Internal {
            &[Some(Memory), Some(Storage), Some(Calldata)]
        } else {
            &[Some(Memory), Some(Calldata)]
        }
    } else if var.is_callable_or_catch_parameter() {
        locs = SmallVec::<[_; 3]>::new();
        locs.push(Some(Memory));
        let mut is_constructor_parameter = false;
        if let Some(hir::ItemId::Function(f)) = var.parent {
            let f = gcx.hir.function(f);
            is_constructor_parameter = f.kind.is_constructor();
            if !is_constructor_parameter {
                func_vis = Some(f.visibility);
            }
            if is_constructor_parameter
                || f.visibility <= hir::Visibility::Internal
                || f.contract.is_some_and(|c| gcx.hir.contract(c).kind.is_library())
            {
                locs.push(Some(Storage));
            }
        }
        if !is_constructor_parameter {
            locs.push(Some(Calldata));
        }
        &locs
    } else if var.is_local_variable() {
        &[Some(Memory), Some(Storage), Some(Calldata)]
    } else {
        &[None]
    };

    let mut var_loc = var.data_location;
    if !allowed.contains(&var_loc) {
        if !ty.references_error() {
            let msg = if !has_reference_or_mapping_type() {
                "data location can only be specified for array, struct or mapping types".to_string()
            } else if let Some(var_loc) = var_loc {
                format!("invalid data location `{var_loc}`")
            } else {
                "expected data location".to_string()
            };
            let mut err = gcx.dcx().err_at(var.span, msg);
            // solc rejects a location on a state variable, and `transient` anywhere but on one,
            // in its parser with a generic error, so those stay uncoded.
            if !var.is_state_variable() && var_loc != Some(Transient) {
                err = err.code(error_code!(6651));
            }
            if has_reference_or_mapping_type() {
                let note = format!(
                    "data location must be {expected} for {vis}{descr}{got}",
                    expected = or_list(
                        allowed.iter().map(|d| format!("`{}`", DataLocation::opt_to_str(*d)))
                    ),
                    vis = if let Some(vis) = func_vis { format!("{vis} ") } else { String::new() },
                    descr = var.description(),
                    got = if let Some(var_loc) = var_loc {
                        format!(", but got `{var_loc}`")
                    } else {
                        String::new()
                    },
                );
                err = err.note(note);
            }
            err.emit();
        }
        var_loc = allowed[0];
    }

    let ty_loc = if var.is_event_or_error_parameter() || var.is_file_level_variable() {
        Memory
    } else if var.is_state_variable() {
        let mut_specified = var.mutability.is_some();
        match var_loc {
            None => {
                if mut_specified {
                    Memory
                } else {
                    Storage
                }
            }
            Some(Transient) => {
                if mut_specified {
                    let msg = "transient cannot be used as data location for constant or immutable variables";
                    gcx.dcx().emit_err(var.span, msg);
                }
                if var.initializer.is_some() {
                    let msg =
                        "initialization of transient storage state variables is not supported";
                    gcx.dcx().emit_err(var.span, msg);
                }
                Transient
            }
            Some(_) => unreachable!(),
        }
    } else if var.is_struct_member() {
        Storage
    } else {
        match var_loc {
            Some(loc @ (Memory | Storage | Calldata)) => loc,
            Some(Transient) => unimplemented!(),
            None => {
                debug_assert!(!has_reference_or_mapping_type(), "data location not properly set");
                Memory
            }
        }
    };

    // Only value types fit in a single transient storage slot.
    // Reference: <https://github.com/argotorg/solidity/blob/v0.8.36/libsolidity/analysis/DeclarationTypeChecker.cpp#L537-L538>
    if ty_loc == Transient && !ty.is_value_type() && !ty.references_error() {
        gcx.dcx().emit_err_code(
            var.span,
            error_code!(1834),
            "transient data location is only supported for value types",
        );
    }

    // solc reports this as a fatal error, so the error type stops follow-up diagnostics. An array
    // stays an array when its length fails to evaluate, so solc reports both errors, unless the
    // innermost element type fails to resolve.
    // Reference: <https://github.com/argotorg/solidity/blob/v0.8.37/libsolidity/analysis/DeclarationTypeChecker.cpp#L527-L535>
    let innermost_element_resolves = || {
        let hir::TypeKind::Array(mut array) = var.ty.kind else { return false };
        while let hir::TypeKind::Array(inner) = array.element.kind {
            array = inner;
        }
        !gcx.type_of_hir_ty(&array.element).references_error()
    };
    if var.is_constant()
        && !ty.is_value_type()
        && !matches!(ty.kind, TyKind::Elementary(ElementaryType::Bytes | ElementaryType::String))
        && (!ty.references_error() || innermost_element_resolves())
    {
        let guar = gcx.dcx().emit_err_code(
            var.span,
            error_code!(9259),
            "only constants of value type and byte array type are implemented",
        );
        return gcx.mk_ty_err(guar);
    }

    ty.with_loc_if_ref(gcx, ty_loc)
}

/// True if referencing the item returns its type directly rather than wrapped in Type().
fn is_value_ns(id: hir::ItemId) -> bool {
    matches!(
        id,
        hir::ItemId::Function(_)
            | hir::ItemId::Variable(_)
            | hir::ItemId::Error(_)
            | hir::ItemId::Event(_)
    )
}

/// Calls `f` on each struct stored in a value of type `ty`, with whether a dynamic array or a
/// mapping sits between the value and the struct.
///
/// Function types do not store their parameter types, so a struct reached only through one is not
/// recursive.
///
/// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/analysis/DeclarationTypeChecker.cpp#L176>
fn visit_stored_structs(
    ty: &hir::Type<'_>,
    dynamic: bool,
    f: &mut impl FnMut(hir::StructId, bool),
) {
    match ty.kind {
        hir::TypeKind::Custom(hir::ItemId::Struct(id)) => f(id, dynamic),
        hir::TypeKind::Array(array) => {
            visit_stored_structs(&array.element, dynamic || array.size.is_none(), f)
        }
        hir::TypeKind::Mapping(mapping) => {
            visit_stored_structs(&mapping.key, true, f);
            visit_stored_structs(&mapping.value, true, f);
        }
        _ => {}
    }
}

#[cfg(false)]
fn log_cache_query(name: &str, key: &dyn fmt::Debug) -> tracing::span::EnteredSpan {
    let guard = trace_span!("query", %name, ?key).entered();
    trace!("entered");
    guard
}

#[cfg(false)]
fn log_cache_query_result(result: &dyn fmt::Debug, hit: bool) {
    trace!(?result, hit);
}

#[cfg(test)]
mod call_arg_tests {
    use super::*;
    use crate::{Compiler, hir::Visit};
    use solar_interface::{Session, config::CompileOpts};
    use std::{collections::BTreeMap, ops::ControlFlow, path::PathBuf};

    struct CallCollector<'hir> {
        hir: &'hir hir::Hir<'hir>,
        calls: Vec<&'hir hir::Expr<'hir>>,
    }

    impl<'hir> Visit<'hir> for CallCollector<'hir> {
        type BreakValue = !;

        fn hir(&self) -> &'hir hir::Hir<'hir> {
            self.hir
        }

        fn visit_expr(&mut self, expr: &'hir hir::Expr<'hir>) -> ControlFlow<Self::BreakValue> {
            if matches!(expr.kind, hir::ExprKind::Call(..)) {
                self.calls.push(expr);
            }
            self.walk_expr(expr)
        }
    }

    fn call_arguments(source: &str, expect_errors: bool) -> BTreeMap<String, Vec<Option<String>>> {
        let sess = Session::builder().opts(CompileOpts::default()).with_test_emitter().build();
        let mut compiler = Compiler::new(sess);

        compiler.enter_mut(|c| {
            let mut pcx = c.parse();
            let file =
                c.sess().source_map().new_source_file(PathBuf::from("test.sol"), source).unwrap();
            pcx.add_file(file);
            pcx.parse();

            assert_eq!(c.lower_asts(), Ok(ControlFlow::Continue(())));
            assert_eq!(c.analysis(), Ok(ControlFlow::Continue(())));
        });
        assert_eq!(compiler.sess().dcx.has_errors().is_err(), expect_errors);

        compiler.enter(|c| {
            let gcx = c.gcx();
            let mut visitor = CallCollector { hir: &gcx.hir, calls: Vec::new() };
            for source in gcx.hir.source_ids() {
                let _ = visitor.visit_nested_source(source);
            }
            visitor
                .calls
                .into_iter()
                .map(|call| {
                    let source_map = gcx.sess.source_map();
                    let call_source = source_map.span_to_snippet(call.span).unwrap();
                    let arguments = (0..3)
                        .map(|index| {
                            gcx.call_arg(call, index)
                                .map(|arg| source_map.span_to_snippet(arg.span).unwrap())
                        })
                        .collect();
                    (call_source, arguments)
                })
                .collect()
        })
    }

    #[test]
    fn call_arg_uses_visible_parameter_order() {
        let calls = call_arguments(
            r#"
struct CollisionHolder {
    function(bool fieldFlag, address fieldAccount) internal pure callback;
}

library L {
    function attached(uint256 self, uint256 first, uint256 second)
        internal
        pure
        returns (uint256)
    {
        return self + first + second;
    }

    function callback(
        CollisionHolder memory self,
        uint256 attachedFirst,
        address attachedAccount
    ) internal pure {
        self;
        attachedFirst;
        attachedAccount;
    }
}

contract D {
    constructor(uint256 first, uint256 second) {
        first;
        second;
    }
}

contract C {
    using L for uint256;
    using L for CollisionHolder;

    struct Pair { uint256 first; uint256 second; }
    event E(uint256 first, uint256 second);
    error Err(uint256 first, uint256 second);

    function target(uint256 first, uint256 second) internal pure {}
    function fieldTarget(bool fieldFlag, address fieldAccount) internal pure {
        fieldFlag;
        fieldAccount;
    }
    function overloaded(uint256 first, uint256 second) internal pure {}
    function overloaded(address recipient, uint256 amount) internal pure {}

    function calls(uint256 receiver) external {
        target(11, 22);
        target({second: 22, first: 11});
        receiver.attached({second: 22, first: 11});
        Pair memory pair = Pair({second: 22, first: 11});
        D created = new D(11, 22);
        emit E({second: 22, first: 11});
        overloaded({amount: 22, recipient: address(11)});
        abi.encode(11, 22, 33);
        CollisionHolder memory collision =
            CollisionHolder({callback: fieldTarget});
        collision.callback({attachedAccount: address(44), attachedFirst: 33});
        pair;
        created;
        collision;
    }

    function fail() external pure {
        revert Err({second: 22, first: 11});
    }

    function decode(bytes memory raw) external pure returns (uint256) {
        return abi.decode({types: (uint256), data: raw});
    }
}
"#,
            false,
        );

        assert_eq!(calls["target(11, 22)"], [Some("11".into()), Some("22".into()), None]);
        assert_eq!(
            calls["target({second: 22, first: 11})"],
            [Some("11".into()), Some("22".into()), None]
        );
        assert_eq!(
            calls["receiver.attached({second: 22, first: 11})"],
            [Some("11".into()), Some("22".into()), None]
        );
        assert_eq!(
            calls["Pair({second: 22, first: 11})"],
            [Some("11".into()), Some("22".into()), None]
        );
        assert_eq!(calls["new D(11, 22)"], [Some("11".into()), Some("22".into()), None]);
        assert_eq!(
            calls["emit E({second: 22, first: 11});"],
            [Some("11".into()), Some("22".into()), None]
        );
        assert_eq!(
            calls["revert Err({second: 22, first: 11});"],
            [Some("11".into()), Some("22".into()), None]
        );
        assert_eq!(
            calls["overloaded({amount: 22, recipient: address(11)})"],
            [Some("address(11)".into()), Some("22".into()), None]
        );
        assert_eq!(calls["address(11)"], [Some("11".into()), None, None]);
        assert_eq!(
            calls["abi.encode(11, 22, 33)"],
            [Some("11".into()), Some("22".into()), Some("33".into())]
        );
        assert_eq!(
            calls["abi.decode({types: (uint256), data: raw})"],
            [Some("raw".into()), Some("(uint256)".into()), None]
        );
        assert_eq!(
            calls["collision.callback({attachedAccount: address(44), attachedFirst: 33})"],
            [Some("33".into()), Some("address(44)".into()), None]
        );
    }

    #[test]
    fn call_arg_handles_error_recovery() {
        let calls = call_arguments(
            r#"
contract C {
    struct Holder {
        function(uint256 first, uint256 second) internal pure callback;
    }

    function ambiguous(uint256 value) internal pure {}
    function ambiguous(int256 value) internal pure {}
    function target(uint256 first, uint256 second) internal pure {}

    function calls() external pure {
        ambiguous({value: 1});
        ambiguous(1);
        abi.encode({value: 1});
        uint256 notCallable = 1;
        notCallable(1);
        new D({second: 22, first: 11});
        function(uint256 first, uint256 second) internal pure callback = target;
        callback({second: 22, first: 11});
        Holder memory holder = Holder({callback: target});
        holder.callback({second: 44, first: 33});
    }
}

contract D {
    constructor(uint256 first, uint256 second) {
        first;
        second;
    }
}
"#,
            true,
        );

        assert_eq!(calls["ambiguous({value: 1})"], [None, None, None]);
        assert_eq!(calls["ambiguous(1)"], [None, None, None]);
        assert_eq!(calls["abi.encode({value: 1})"], [None, None, None]);
        assert_eq!(calls["notCallable(1)"], [None, None, None]);
        assert_eq!(
            calls["new D({second: 22, first: 11})"],
            [Some("11".into()), Some("22".into()), None]
        );
        assert_eq!(
            calls["callback({second: 22, first: 11})"],
            [Some("11".into()), Some("22".into()), None]
        );
        assert_eq!(
            calls["holder.callback({second: 44, first: 33})"],
            [Some("33".into()), Some("44".into()), None]
        );
    }
}
