//! AST traversal helpers over [`Visit`].
use solar_parse::{
    ast::{Expr, ExprKind, IndexKind, SourceUnit, Stmt, Type, visit::Visit},
    interface::data_structures::Never,
};
use std::ops::ControlFlow;

/// Calls `f` on every statement directly nested in `s` (not on `s`, and not deeper).
pub(crate) fn sub_stmts<'a>(s: &'a Stmt<'a>, f: &mut dyn FnMut(&'a Stmt<'a>)) {
    struct V<'f, 'a>(&'f mut dyn FnMut(&'a Stmt<'a>));
    impl<'a> Visit<'a> for V<'_, 'a> {
        type BreakValue = Never;
        fn visit_stmt(&mut self, s: &'a Stmt<'a>) -> ControlFlow<Never> {
            (self.0)(s);
            ControlFlow::Continue(())
        }
    }
    let _ = V(f).walk_stmt(s);
}

/// Calls `f` on every expression directly in `s`: not in nested statements, and not on the
/// subexpressions of those expressions.
pub(crate) fn stmt_exprs<'a>(s: &'a Stmt<'a>, f: &mut dyn FnMut(&'a Expr<'a>)) {
    struct V<'f, 'a>(&'f mut dyn FnMut(&'a Expr<'a>));
    impl<'a> Visit<'a> for V<'_, 'a> {
        type BreakValue = Never;
        fn visit_stmt(&mut self, _: &'a Stmt<'a>) -> ControlFlow<Never> {
            ControlFlow::Continue(())
        }
        fn visit_expr(&mut self, e: &'a Expr<'a>) -> ControlFlow<Never> {
            (self.0)(e);
            ControlFlow::Continue(())
        }
    }
    let _ = V(f).walk_stmt(s);
}

/// Calls `f` on `s` and every statement nested in it, in pre-order.
pub(crate) fn all_stmts<'a>(s: &'a Stmt<'a>, f: &mut dyn FnMut(&'a Stmt<'a>)) {
    struct V<'f, 'a>(&'f mut dyn FnMut(&'a Stmt<'a>));
    impl<'a> Visit<'a> for V<'_, 'a> {
        type BreakValue = Never;
        fn visit_stmt(&mut self, s: &'a Stmt<'a>) -> ControlFlow<Never> {
            (self.0)(s);
            self.walk_stmt(s)
        }
    }
    let _ = V(f).visit_stmt(s);
}

/// Calls `f` on `e` and every subexpression of it, in pre-order.
pub(crate) fn sub_exprs<'a>(e: &'a Expr<'a>, f: &mut dyn FnMut(&'a Expr<'a>)) {
    struct V<'f, 'a>(&'f mut dyn FnMut(&'a Expr<'a>));
    impl<'a> Visit<'a> for V<'_, 'a> {
        type BreakValue = Never;
        fn visit_expr(&mut self, e: &'a Expr<'a>) -> ControlFlow<Never> {
            (self.0)(e);
            self.walk_expr(e)
        }
    }
    let _ = V(f).visit_expr(e);
}

/// Calls `f` on every direct subexpression of `e` (not on `e`, and not deeper).
pub(crate) fn sub_exprs_direct<'a>(e: &'a Expr<'a>, f: &mut dyn FnMut(&'a Expr<'a>)) {
    struct V<'f, 'a>(&'f mut dyn FnMut(&'a Expr<'a>));
    impl<'a> Visit<'a> for V<'_, 'a> {
        type BreakValue = Never;
        fn visit_expr(&mut self, e: &'a Expr<'a>) -> ControlFlow<Never> {
            (self.0)(e);
            ControlFlow::Continue(())
        }
    }
    let _ = V(f).walk_expr(e);
}

/// Root variable name of an lvalue (`a[i][j].x` -> `a`).
/// The identifiers `root` names, with their spans.
pub(crate) fn root_idents<'a>(e: &'a Expr<'a>) -> Vec<solar_parse::interface::Ident> {
    match &e.peel_parens().kind {
        ExprKind::Ident(i) => vec![*i],
        ExprKind::Index(b, _) | ExprKind::Member(b, _) => root_idents(b),
        ExprKind::Tuple(xs) => {
            xs.iter().filter_map(|x| x.as_ref().unspan()).flat_map(|x| root_idents(x)).collect()
        }
        _ => vec![],
    }
}

pub(crate) fn root<'a>(e: &'a Expr<'a>) -> Vec<String> {
    match &e.peel_parens().kind {
        ExprKind::Ident(i) => vec![i.as_str().to_string()],
        ExprKind::Index(b, _) | ExprKind::Member(b, _) => root(b),
        ExprKind::Tuple(xs) => {
            xs.iter().filter_map(|x| x.as_ref().unspan()).flat_map(|x| root(x)).collect()
        }
        _ => vec![],
    }
}

/// Calls `f` on every type written in `u`, and on every size of an array type written in
/// expression position, such as `uint256[N]` in `abi.decode(d, (uint256[N]))`.
pub(crate) fn all_types<'a>(u: &'a SourceUnit<'a>, f: &mut dyn FnMut(TypeSite<'a>)) {
    struct V<'f, 'a>(&'f mut dyn FnMut(TypeSite<'a>));
    impl<'a> Visit<'a> for V<'_, 'a> {
        type BreakValue = Never;
        fn visit_ty(&mut self, t: &'a Type<'a>) -> ControlFlow<Never> {
            (self.0)(TypeSite::Type(t));
            self.walk_ty(t)
        }
        fn visit_expr(&mut self, e: &'a Expr<'a>) -> ControlFlow<Never> {
            if let ExprKind::Index(base, IndexKind::Index(Some(size))) = &e.kind
                && is_type_expr(base)
            {
                (self.0)(TypeSite::Size(size));
            }
            self.walk_expr(e)
        }
    }
    let _ = V(f).visit_source_unit(u);
}

/// A place [`all_types`] reports.
pub(crate) enum TypeSite<'a> {
    /// A type node.
    Type(&'a Type<'a>),
    /// The size of an array type written as an expression.
    Size(&'a Expr<'a>),
}

fn is_type_expr(e: &Expr<'_>) -> bool {
    match &e.peel_parens().kind {
        ExprKind::Type(_) => true,
        ExprKind::Index(base, _) => is_type_expr(base),
        _ => false,
    }
}

/// Calls `f` on the name of every declaration in `u`: contracts, functions and modifiers,
/// structs and their fields, enums and their members, user-defined value types, events, errors,
/// variables (state variables, constants, parameters, returns and locals) and the names imports
/// bring into scope.
pub(crate) fn declared_names<'a>(u: &'a SourceUnit<'a>, f: &mut dyn FnMut(&str)) {
    use solar_parse::ast::{
        ImportDirective, ImportItems, ItemContract, ItemEnum, ItemError, ItemEvent, ItemFunction,
        ItemStruct, ItemUdvt, VariableDefinition,
    };
    struct V<'f>(&'f mut dyn FnMut(&str));
    impl<'a> Visit<'a> for V<'_> {
        type BreakValue = Never;
        fn visit_import_directive(&mut self, i: &'a ImportDirective<'a>) -> ControlFlow<Never> {
            match &i.items {
                ImportItems::Plain(alias) => alias.iter().for_each(|a| (self.0)(a.as_str())),
                ImportItems::Aliases(paths) => {
                    for (name, alias) in paths.iter() {
                        (self.0)(alias.as_ref().unwrap_or(name).as_str());
                    }
                }
                ImportItems::Glob(alias) => (self.0)(alias.as_str()),
            }
            ControlFlow::Continue(())
        }
        fn visit_item_contract(&mut self, c: &'a ItemContract<'a>) -> ControlFlow<Never> {
            (self.0)(c.name.as_str());
            self.walk_item_contract(c)
        }
        fn visit_item_function(&mut self, func: &'a ItemFunction<'a>) -> ControlFlow<Never> {
            if let Some(n) = func.header.name {
                (self.0)(n.as_str());
            }
            self.walk_item_function(func)
        }
        fn visit_item_struct(&mut self, s: &'a ItemStruct<'a>) -> ControlFlow<Never> {
            (self.0)(s.name.as_str());
            self.walk_item_struct(s)
        }
        fn visit_item_enum(&mut self, e: &'a ItemEnum<'a>) -> ControlFlow<Never> {
            (self.0)(e.name.as_str());
            e.variants.iter().for_each(|v| (self.0)(v.name.as_str()));
            ControlFlow::Continue(())
        }
        fn visit_item_udvt(&mut self, u: &'a ItemUdvt<'a>) -> ControlFlow<Never> {
            (self.0)(u.name.as_str());
            self.walk_item_udvt(u)
        }
        fn visit_item_error(&mut self, e: &'a ItemError<'a>) -> ControlFlow<Never> {
            (self.0)(e.name.as_str());
            self.walk_item_error(e)
        }
        fn visit_item_event(&mut self, e: &'a ItemEvent<'a>) -> ControlFlow<Never> {
            (self.0)(e.name.as_str());
            self.walk_item_event(e)
        }
        fn visit_variable_definition(
            &mut self,
            v: &'a VariableDefinition<'a>,
        ) -> ControlFlow<Never> {
            if let Some(n) = v.name {
                (self.0)(n.as_str());
            }
            self.walk_variable_definition(v)
        }
    }
    let _ = V(f).visit_source_unit(u);
}

/// Calls `f` with the name of every variable `u` declares (state variables, parameters, returns
/// and locals, at any depth).
pub(crate) fn variable_names<'a>(u: &'a SourceUnit<'a>, f: &mut dyn FnMut(&str)) {
    use solar_parse::ast::VariableDefinition;
    struct V<'f>(&'f mut dyn FnMut(&str));
    impl<'a> Visit<'a> for V<'_> {
        type BreakValue = Never;
        fn visit_variable_definition(
            &mut self,
            v: &'a VariableDefinition<'a>,
        ) -> ControlFlow<Never> {
            if let Some(n) = v.name {
                (self.0)(n.as_str());
            }
            self.walk_variable_definition(v)
        }
    }
    let _ = V(f).visit_source_unit(u);
}
