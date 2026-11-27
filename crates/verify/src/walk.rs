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
