//! Ports of the driver's walks over the AST JSON: internal call dispatch, reachability, the sibling
//! code a contract runs inline, recursion and the shapes of loops.

use super::*;

/// Internal calls resolved as they run in the most-derived contract of `lin` (its contracts, most
/// derived first), as solc resolves virtual calls: an unqualified call or modifier invocation runs
/// the first function (same name and parameter types) or modifier (same name) in `lin`,
/// `super.f()` in contract X the first such function after X, and a qualified `C.f()` or `C.m` the
/// one it names.
pub(super) struct Dispatch<'a> {
    lin: Vec<&'a Value>,
    /// Every function and modifier of `lin`'s contracts, in walk order.
    pub(super) callables: Vec<(i64, &'a Value)>,
    by_id: FxHashMap<i64, &'a Value>,
    home: FxHashMap<i64, usize>,
}

impl<'a> Dispatch<'a> {
    pub(super) fn new(lin: &[&'a Value]) -> Self {
        let mut callables = Vec::new();
        let mut by_id = FxHashMap::default();
        let mut home = FxHashMap::default();
        for (i, c) in lin.iter().enumerate() {
            for n in walk(c) {
                if is_callable(n)
                    && let Some(id) = int(n, "id")
                    && by_id.insert(id, n).is_none()
                {
                    callables.push((id, n));
                    home.insert(id, i);
                }
            }
        }
        Self { lin: lin.to_vec(), callables, by_id, home }
    }

    /// Parameter types without data locations.
    fn params(n: &Value) -> Vec<String> {
        let list = obj(n, "parameters").map_or(&[][..], |p| arr(p, "parameters"));
        list.iter()
            .map(|q| {
                let mut t = ty(q).to_string();
                for loc in [" storage pointer", " storage ref", " memory", " calldata"] {
                    t = t.replace(loc, "");
                }
                t
            })
            .collect()
    }

    fn first_after(&self, r: i64, after: usize) -> Option<i64> {
        let want = self.by_id[&r];
        let kind = nt(want);
        for c in self.lin.iter().skip(after) {
            for n in nodes(c) {
                let Some(id) = int(n, "id") else { continue };
                if self.by_id.contains_key(&id)
                    && nt(n) == kind
                    && matches!(n.get("kind").and_then(Value::as_str), None | Some("function"))
                    && s(n, "name") == s(want, "name")
                    && (kind == "ModifierDefinition" || Self::params(n) == Self::params(want))
                {
                    return Some(id);
                }
            }
        }
        None
    }

    /// The callable a call or invocation naming `r` runs, if `r` is one: `e` is the callee or the
    /// modifier's name, `site` the callable the call is in.
    pub(super) fn target(
        &self,
        r: Option<i64>,
        e: Option<&Value>,
        site: Option<i64>,
    ) -> Option<i64> {
        let r = r.filter(|r| self.by_id.contains_key(r))?;
        let null = Value::Null;
        let e = e.unwrap_or(&null);
        if nt(e) == "MemberAccess"
            && let Some(base) = obj(e, "expression")
            && nt(base) == "Identifier"
            && s(base, "name") == "super"
            && let Some(&home) = site.and_then(|site| self.home.get(&site))
        {
            return self.first_after(r, home + 1);
        }
        if nt(e) == "MemberAccess" || (nt(e) == "IdentifierPath" && s(e, "name").contains('.')) {
            return Some(r);
        }
        Some(self.first_after(r, 0).unwrap_or(r))
    }
}

/// The nodes reachable from `roots` (each with the callable it runs in) through internal calls and
/// modifier invocations, resolved as they run in `lin`'s most derived contract, else to the inlined
/// sibling code `extra`; and whether some call could not be resolved.
pub(super) fn callable_reach<'a>(
    lin: &[&'a Value],
    extra: &[&'a Value],
    roots: Vec<(&'a Value, Option<i64>)>,
) -> (FxHashSet<usize>, bool) {
    let disp = Dispatch::new(lin);
    let mut defs: FxHashMap<i64, &Value> = disp.callables.iter().copied().collect();
    for f in extra {
        for n in walk(f) {
            if is_callable(n)
                && let Some(id) = int(n, "id")
            {
                defs.entry(id).or_insert(n);
            }
        }
    }
    let resolve = |r: Option<i64>, e: Option<&Value>, site: Option<i64>| {
        disp.target(r, e, site).or(r.filter(|r| defs.contains_key(r)))
    };
    let bases: FxHashSet<i64> = lin.iter().filter_map(|c| int(c, "id")).collect();
    let mut unresolved = false;
    let mut seen = FxHashSet::default();
    let mut reach = FxHashSet::default();
    let mut todo = roots;
    while let Some((node, site)) = todo.pop() {
        if !seen.insert(key(node)) {
            continue;
        }
        for m in walk(node) {
            reach.insert(key(m));
            match nt(m) {
                "ModifierInvocation" => {
                    let name = obj(m, "modifierName");
                    let r = name.and_then(|n| int(n, "referencedDeclaration"));
                    if let Some(k) = resolve(r, name, site) {
                        todo.push((defs[&k], Some(k)));
                    } else if !r.is_some_and(|r| bases.contains(&r)) {
                        unresolved = true;
                    }
                }
                "BinaryOperation" | "UnaryOperation"
                    if m.get("function").is_some_and(|f| !f.is_null()) =>
                {
                    match int(m, "function").filter(|r| defs.contains_key(r)) {
                        Some(k) => todo.push((defs[&k], Some(k))),
                        None => unresolved = true,
                    }
                }
                "FunctionCall" if s(m, "kind") == "functionCall" => {
                    let null = Value::Null;
                    let e = obj(m, "expression").unwrap_or(&null);
                    let r = int(e, "referencedDeclaration");
                    if let Some(k) = resolve(r, Some(e), site) {
                        todo.push((defs[&k], Some(k)));
                    } else if r.is_some_and(|r| r < 0) {
                        // A builtin.
                    } else if ty(e).contains(" internal") {
                        unresolved = true;
                    }
                }
                _ => {}
            }
        }
    }
    (reach, unresolved)
}

/// The nodes creation can run: every constructor of `lin` and every state variable initializer,
/// and what they reach.
pub(super) fn creation_reach<'a>(
    lin: &[&'a Value],
    extra: &[&'a Value],
) -> (FxHashSet<usize>, bool) {
    let mut roots = Vec::new();
    for c in lin {
        for n in walk(c) {
            if nt(n) == "FunctionDefinition" && s(n, "kind") == "constructor" {
                roots.push((n, int(n, "id")));
            }
        }
    }
    for c in lin {
        for n in nodes(c) {
            if nt(n) == "VariableDeclaration"
                && n.get("stateVariable").and_then(Value::as_bool) == Some(true)
                && let Some(v) = obj(n, "value")
            {
                roots.push((v, None));
            }
        }
    }
    callable_reach(lin, extra, roots)
}

/// The nodes a call of the runtime can run: every public or external function, fallback and
/// receive of `lin`, and what they reach.
pub(super) fn runtime_reach<'a>(
    lin: &[&'a Value],
    extra: &[&'a Value],
) -> (FxHashSet<usize>, bool) {
    let mut roots = Vec::new();
    for c in lin {
        for n in nodes(c) {
            if nt(n) == "FunctionDefinition"
                && (matches!(s(n, "kind"), "fallback" | "receive")
                    || (s(n, "kind") == "function"
                        && matches!(s(n, "visibility"), "public" | "external")))
            {
                roots.push((n, int(n, "id")));
            }
        }
    }
    callable_reach(lin, extra, roots)
}

/// The loops only creation runs; empty when a call cannot be resolved.
pub(super) fn creation_only_loops(lin: &[&Value], extra: &[&Value]) -> FxHashSet<usize> {
    let (creation, cu) = creation_reach(lin, extra);
    let (runtime, ru) = runtime_reach(lin, extra);
    if cu || ru {
        return FxHashSet::default();
    }
    lin.iter()
        .chain(extra)
        .flat_map(|c| walk(c))
        .filter(|m| is_loop(m) && creation.contains(&key(m)) && !runtime.contains(&key(m)))
        .map(key)
        .collect()
}

/// A library or free function the contract runs inline, with the library declaring it.
pub(super) type Inlined<'a> = (&'a Value, Option<&'a Value>);

/// The code of the closure's other units the contract runs inline, wherever the sources
/// `units` declare it, and the calls that run a library's deployed code instead (call, library,
/// function).
pub(super) fn sibling_code<'a>(
    units: &[&'a Value],
    lin: &[&'a Value],
) -> (Vec<Inlined<'a>>, Vec<(&'a Value, String, String)>) {
    let mut owner: FxHashMap<i64, Inlined<'a>> = FxHashMap::default();
    for unit in units.iter().flat_map(|ast| nodes(ast)) {
        if nt(unit) == "ContractDefinition" {
            for n in walk(unit) {
                if is_callable(n)
                    && let Some(id) = int(n, "id")
                {
                    owner.insert(id, (n, Some(unit)));
                }
            }
        } else if nt(unit) == "FunctionDefinition"
            && let Some(id) = int(unit, "id")
        {
            owner.insert(id, (unit, None));
        }
    }
    let own: FxHashSet<i64> =
        lin.iter().flat_map(|c| walk(c)).filter_map(|n| int(n, "id")).collect();
    let inlined = |r: i64, here: &Value, e: Option<&Value>| -> bool {
        let Some(&(node, unit)) = owner.get(&r) else { return false };
        if own.contains(&r) {
            return false;
        }
        let Some(unit) = unit else { return true };
        if s(unit, "contractKind") != "library" {
            return false;
        }
        if matches!(s(node, "visibility"), "internal" | "private")
            || nt(node) == "ModifierDefinition"
        {
            return true;
        }
        key(unit) == key(here) && e.is_some_and(|e| nt(e) == "Identifier")
    };
    let mut reached = Vec::new();
    let mut delegate = Vec::new();
    let mut seen = FxHashSet::default();
    let mut todo: Vec<(&Value, &Value)> = lin.iter().map(|c| (*c, *c)).collect();
    while let Some((root, here)) = todo.pop() {
        for n in walk(root) {
            let t = nt(n);
            let mut refs: Vec<(i64, Option<&Value>)> = Vec::new();
            if t == "FunctionCall" && s(n, "kind") == "functionCall" {
                let null = Value::Null;
                let e = obj(n, "expression").unwrap_or(&null);
                if let Some(r) = int(e, "referencedDeclaration")
                    && !own.contains(&r)
                    && let Some(&(node, Some(unit))) = owner.get(&r)
                    && s(unit, "contractKind") == "library"
                    && matches!(s(node, "visibility"), "public" | "external")
                    && !inlined(r, here, Some(e))
                {
                    delegate.push((n, s(unit, "name").to_string(), s(node, "name").to_string()));
                }
            } else if matches!(t, "BinaryOperation" | "UnaryOperation")
                && let Some(f) = int(n, "function")
            {
                refs.push((f, None));
            }
            if matches!(t, "Identifier" | "MemberAccess" | "IdentifierPath")
                && let Some(r) = int(n, "referencedDeclaration")
            {
                refs.push((r, Some(n)));
            }
            for (r, e) in refs {
                if seen.contains(&r) || !inlined(r, here, e) {
                    continue;
                }
                seen.insert(r);
                let (node, unit) = owner[&r];
                reached.push((node, unit));
                todo.push((node, unit.unwrap_or(node)));
            }
        }
    }
    (reached, delegate)
}

/// A cycle of internal calls: its callables' names, sorted, and its first call site.
pub(super) type Cycle<'a> = (Vec<String>, &'a Value, i64);

/// The contract's recursion: each strongly connected component of its internal call graph with a
/// cycle that its own code reaches, and the calls through internal function values.
pub(super) fn recursion_cycles<'a>(
    lin: &[&'a Value],
    variables: &FxHashSet<i64>,
    extra: &[&'a Value],
) -> (Vec<Cycle<'a>>, Vec<&'a Value>) {
    let disp = Dispatch::new(lin);
    let own: Vec<i64> = disp.callables.iter().map(|&(id, _)| id).collect();
    let mut order = own.clone();
    let mut callables: FxHashMap<i64, &Value> = disp.callables.iter().copied().collect();
    for f in extra {
        for n in walk(f) {
            if nt(n) == "FunctionDefinition"
                && let Some(id) = int(n, "id")
                && !callables.contains_key(&id)
            {
                callables.insert(id, n);
                order.push(id);
            }
        }
    }
    let mut edges: FxHashMap<i64, Vec<i64>> = FxHashMap::default();
    let mut site: FxHashMap<(i64, i64), &Value> = FxHashMap::default();
    let mut values = Vec::new();
    for &cid in &order {
        let c = callables[&cid];
        let mut out = Vec::new();
        for n in walk(c) {
            let (r, e) = match nt(n) {
                "ModifierInvocation" => {
                    let name = obj(n, "modifierName");
                    (name.and_then(|m| int(m, "referencedDeclaration")), name)
                }
                "FunctionCall" if s(n, "kind") == "functionCall" => {
                    let null = &Value::Null;
                    let e = obj(n, "expression").unwrap_or(null);
                    let t = ty(e);
                    let r = int(e, "referencedDeclaration");
                    let internal_value = t.starts_with("function (") && !t.contains(" external");
                    let named = matches!(nt(e), "Identifier" | "MemberAccess");
                    let other = matches!(
                        nt(e),
                        "ElementaryTypeNameExpression" | "NewExpression" | "FunctionCallOptions"
                    );
                    if internal_value
                        && (if named { r.is_some_and(|r| variables.contains(&r)) } else { !other })
                    {
                        values.push((cid, n));
                    }
                    (r, obj(n, "expression"))
                }
                _ => continue,
            };
            let r = disp.target(r, e, Some(cid)).or(r);
            if let Some(r) = r.filter(|r| callables.contains_key(r)) {
                out.push(r);
                site.entry((cid, r)).or_insert(n);
            }
        }
        edges.insert(cid, out);
    }
    // Tarjan's strongly connected components, iteratively.
    let mut index: FxHashMap<i64, usize> = FxHashMap::default();
    let mut low: FxHashMap<i64, usize> = FxHashMap::default();
    let mut on = FxHashSet::default();
    let mut stack = Vec::new();
    let mut sccs = Vec::new();
    for &root in &order {
        if index.contains_key(&root) {
            continue;
        }
        let i = index.len();
        index.insert(root, i);
        low.insert(root, i);
        stack.push(root);
        on.insert(root);
        let mut work = vec![(root, 0usize)];
        while let Some(&mut (v, ref mut next)) = work.last_mut() {
            if let Some(&w) = edges[&v].get(*next) {
                *next += 1;
                if !index.contains_key(&w) {
                    let i = index.len();
                    index.insert(w, i);
                    low.insert(w, i);
                    stack.push(w);
                    on.insert(w);
                    work.push((w, 0));
                } else if on.contains(&w) {
                    let l = low[&v].min(index[&w]);
                    low.insert(v, l);
                }
                continue;
            }
            work.pop();
            if let Some(&(u, _)) = work.last() {
                let l = low[&u].min(low[&v]);
                low.insert(u, l);
            }
            if low[&v] == index[&v] {
                let mut comp = Vec::new();
                while let Some(w) = stack.pop() {
                    on.remove(&w);
                    comp.push(w);
                    if w == v {
                        break;
                    }
                }
                sccs.push(comp);
            }
        }
    }
    let mut reached: FxHashSet<i64> = own.iter().copied().collect();
    let mut todo = own;
    while let Some(v) = todo.pop() {
        for &w in &edges[&v] {
            if reached.insert(w) {
                todo.push(w);
            }
        }
    }
    let values = values.into_iter().filter(|(c, _)| reached.contains(c)).map(|(_, n)| n).collect();
    let offset =
        |n: &Value| s(n, "src").split(':').next().and_then(|o| o.parse::<i64>().ok()).unwrap_or(0);
    let mut cycles = Vec::new();
    for comp in sccs {
        let members: FxHashSet<i64> = comp.iter().copied().collect();
        let inner: Vec<(i64, i64)> = comp
            .iter()
            .flat_map(|&x| edges[&x].iter().filter(|y| members.contains(y)).map(move |&y| (x, y)))
            .collect();
        if inner.is_empty() || !comp.iter().any(|m| reached.contains(m)) {
            continue;
        }
        let first = *inner.iter().min_by_key(|xy| offset(site[xy])).expect("not empty");
        let mut names: Vec<String> =
            comp.iter().map(|m| callable_name(callables[m]).to_string()).collect();
        names.sort();
        // The callable the cycle's first call is in, for its measure.
        cycles.push((names, site[&first], first.0));
    }
    (cycles, values)
}

// --- loops -----------------------------------------------------------------------------------

/// The callee's name of a call through an identifier.
fn callee(n: &Value) -> &str {
    obj(n, "expression").filter(|e| nt(e) == "Identifier").map_or("", |e| s(e, "name"))
}

/// The builtin a call invokes (`require`, `assert` or `revert`), by the kind of function sema
/// resolved its callee to (the type of the call's expression, which parentheses keep), never by
/// its spelling: a user function named `require` is no builtin, and `(require)(c)` is one.
fn builtin_call(n: &Value) -> Option<&'static str> {
    if nt(n) != "FunctionCall" {
        return None;
    }
    let e = obj(n, "expression")?;
    let id = e.get("typeDescriptions").map_or("", |t| s(t, "typeIdentifier"));
    ["require", "assert", "revert"].into_iter().find(|b| {
        id.strip_prefix("t_function_")
            .and_then(|r| r.strip_prefix(b))
            .is_some_and(|r| r.starts_with('_'))
    })
}

/// The builtin or the function of that name a call invokes, for the checks that refuse either
/// (the builtin by [`builtin_call`], else the callee's spelling).
fn exit_like(n: &Value) -> Option<&str> {
    builtin_call(n).or_else(|| {
        let c = callee(n);
        (nt(n) == "FunctionCall" && matches!(c, "require" | "revert" | "assert")).then_some(c)
    })
}

/// What a loop's iteration (its body, and a for loop's update) contains that matters to the loop
/// routes, each named once, in the order the driver checks them.
pub(super) fn body_words(parts: &[&Value]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |w: &str| {
        if !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    };
    for top in parts {
        for n in walk(top) {
            match nt(n) {
                t if is_loop(n) && !t.is_empty() => add("loop"),
                "Break" => add("break"),
                "InlineAssembly" => add("assembly"),
                "Continue" => add("continue"),
                "Return" => add("return"),
                "EmitStatement" => add("log"),
                "RevertStatement" => add("revert"),
                "FunctionCall" if exit_like(n).is_some() => add(exit_like(n).unwrap_or_default()),
                "UnaryOperation" => match s(n, "operator") {
                    "delete" => add("delete"),
                    "--" => {
                        let sub = obj(n, "subExpression");
                        if sub.is_some_and(|e| nt(e) == "Identifier") && ty(n) == "uint256" {
                            add("decrement");
                        } else {
                            add("decrement of other than a uint256 local");
                        }
                    }
                    "++" => {
                        let sub = obj(n, "subExpression");
                        if sub.is_some_and(|e| matches!(nt(e), "IndexAccess" | "MemberAccess")) {
                            add("increment of an element or member");
                        } else if ty(n) != "uint256" {
                            add("increment of other than a uint256");
                        }
                    }
                    _ => {}
                },
                "Assignment" if obj(n, "leftHandSide").is_some_and(|l| nt(l) == "IndexAccess") => {
                    add("mapping write");
                }
                _ => {}
            }
        }
    }
    out
}

/// Where a loop's own source (`parts`: its condition, body and update) leaves an iteration early
/// or the loop, in source order: its own `break`s and `continue`s (not those of a loop nested in
/// it), and every `return`, `revert`, `require` and `assert`, nested loops included.
// NOTE: inline assembly's halts (`return`, `revert`, `stop`) are not listed: the assembly
// block is a feature outside the subset, which the source facts report on their own.
pub(super) fn loop_exits(cx: &Cx<'_>, parts: &[&Value]) -> Vec<LoopExit> {
    let nodes: Vec<&Value> = parts.iter().flat_map(|p| walk(p)).collect();
    // The `break`s and `continue`s of the loops nested in this one, which leave those.
    let nested: Vec<&Value> = nodes
        .iter()
        .filter(|n| is_loop(n))
        .flat_map(|l| walk(l))
        .filter(|n| matches!(nt(n), "Break" | "Continue"))
        .collect();
    let own = |n: &Value| !nested.iter().any(|m| std::ptr::eq(*m, n));
    let mut out: Vec<LoopExit> = nodes
        .into_iter()
        .filter_map(|n| {
            let kind = match nt(n) {
                "Break" if own(n) => ExitKind::Break,
                "Continue" if own(n) => ExitKind::Continue,
                "Return" => ExitKind::Return,
                "RevertStatement" => ExitKind::Revert,
                "FunctionCall" => match builtin_call(n)? {
                    "revert" => ExitKind::Revert,
                    "require" => ExitKind::Require,
                    _ => ExitKind::Assert,
                },
                _ => return None,
            };
            Some(LoopExit { kind, span: cx.span(n) })
        })
        .collect();
    out.sort_by_key(|e| (e.span.start, e.span.end));
    out
}

/// Why an iteration made of `parts` is certainly outside the counted loop's erasure.
fn iteration_refusal(parts: &[&Value], while_loop: bool) -> Option<String> {
    for top in parts {
        for n in walk(top) {
            let t = nt(n);
            if is_loop(n) {
                return Some(
                    "a nested loop: the erasure covers one loop, whose body has none".into(),
                );
            }
            if matches!(t, "Break" | "Continue") {
                return Some(format!(
                    "{} in the loop: an iteration must run to its end",
                    t.to_lowercase()
                ));
            }
            if t == "Return" {
                return Some("return in the loop: an iteration must run to its end".into());
            }
            if t == "EmitStatement" {
                return Some("the loop emits a log: an iteration may only add one to words".into());
            }
            if t == "RevertStatement" {
                return Some(
                    "revert in the loop: an iteration may only fail with Panic(0x11)".into(),
                );
            }
            if let Some(c @ ("require" | "revert")) = exit_like(n) {
                return Some(format!(
                    "{c} in the loop: an iteration may only fail with Panic(0x11)"
                ));
            }
            if exit_like(n) == Some("assert") {
                return Some("assert in the loop: it fails with Panic(0x01), and an iteration may only fail with Panic(0x11)".into());
            }
            let op = s(n, "operator");
            if t == "UnaryOperation" && op == "delete" {
                return Some("delete in the loop: an iteration may only add one to words".into());
            }
            if t == "UnaryOperation" && op == "--" && !while_loop {
                return Some(
                    "a decrement in the loop: an iteration may only add one to words".into(),
                );
            }
            if t == "UnaryOperation" && op == "--" {
                let sub = obj(n, "subExpression");
                if !sub.is_some_and(|e| nt(e) == "Identifier") || ty(n) != "uint256" {
                    return Some("`--` on something other than a uint256 local in the while loop: eraseWhile steps local words only".into());
                }
            }
            if t == "UnaryOperation" && op == "++" {
                let sub = obj(n, "subExpression");
                if sub.is_some_and(|e| matches!(nt(e), "IndexAccess" | "MemberAccess")) {
                    return Some("`++` on an indexed or member expression in the loop: the erasure steps locals and storage fields only".into());
                }
                if ty(n) != "uint256" {
                    let what = if ty(n).is_empty() { "non-word" } else { ty(n) };
                    return Some(format!(
                        "`++` on a {what} in the loop: the erasure steps uint256 words only"
                    ));
                }
            }
            if t == "Assignment" && obj(n, "leftHandSide").is_some_and(|l| nt(l) == "IndexAccess") {
                return Some("the loop writes a mapping or array element: an iteration may write constant slots only".into());
            }
        }
    }
    None
}

/// Why `lp`, in the function or modifier `f` with `count` loops, is certainly outside the erasure.
pub(super) fn loop_refusal(lp: &Value, f: &Value, count: usize) -> Option<String> {
    let name = if callable_name(f).is_empty() { "?" } else { callable_name(f) };
    if nt(f) == "ModifierDefinition" {
        return Some(format!(
            "a loop in modifier {name}: the erasure covers a loop in an external function's own body"
        ));
    }
    let kind = s(f, "kind");
    if matches!(kind, "constructor" | "fallback" | "receive") {
        return Some(format!(
            "a loop in the {kind}: the erasure covers a loop in an external function's own body"
        ));
    }
    let vis = s(f, "visibility");
    if matches!(vis, "internal" | "private") {
        return Some(format!(
            "a loop in {vis} function {name}: the erasure covers a loop in an external function's own body, not in a callee"
        ));
    }
    let null = Value::Null;
    let body = obj(lp, "body").unwrap_or(&null);
    let many =
        || format!("{count} loops in {name}: the cut certificate covers one loop per function");
    match nt(lp) {
        "WhileStatement" => {
            if let Some(why) = iteration_refusal(&[body], true) {
                return Some(why);
            }
            (count > 1).then(many)
        }
        "DoWhileStatement" => {
            Some("a do-while loop: the erasure covers counted for loops only".into())
        }
        _ => {
            let update = obj(lp, "loopExpression").unwrap_or(&null);
            if let Some(why) = iteration_refusal(&[body, update], false) {
                return Some(why);
            }
            if count > 1 {
                return Some(many());
            }
            let Some(c) = obj(lp, "condition") else {
                return Some(
                    "a for loop without a condition: the erasure needs `counter < bound`".into(),
                );
            };
            if nt(c) != "BinaryOperation" || s(c, "operator") != "<" {
                let op = if nt(c) == "BinaryOperation" { s(c, "operator") } else { nt(c) };
                return Some(format!("the loop's condition is `{op}`, not `counter < bound`"));
            }
            if !obj(c, "leftExpression").is_some_and(|l| nt(l) == "Identifier") {
                return Some("the left side of the loop's condition is not a variable: the erasure needs `counter < bound`".into());
            }
            None
        }
    }
}

/// Every loop of a contract's own functions and modifiers, with its holder and why the erasure
/// certainly does not cover it.
pub(super) fn loop_shapes(c: &Value) -> Vec<(&Value, &Value, Option<String>)> {
    let mut out = Vec::new();
    for f in nodes(c).filter(|n| is_callable(n)) {
        let loops: Vec<&Value> = obj(f, "body")
            .map(walk)
            .unwrap_or_default()
            .into_iter()
            .filter(|n| is_loop(n))
            .collect();
        for lp in &loops {
            out.push((*lp, f, loop_refusal(lp, f, loops.len())));
        }
    }
    out
}

// --- closed trip counts ----------------------------------------------------------------------

fn is_uint256_local(d: Option<&Value>) -> bool {
    d.is_some_and(|d| {
        nt(d) == "VariableDeclaration"
            && d.get("stateVariable").and_then(Value::as_bool) == Some(false)
            && s(d, "storageLocation") == "default"
            && ty(d) == "uint256"
    })
}

fn word(e: Option<&Value>, env: &FxHashMap<i64, U256>) -> Option<U256> {
    let e = e?;
    number(e).or_else(|| ident(e).and_then(|r| env.get(&r).copied()))
}

fn counter_init(lp: &Value, holder: &Value) -> Option<(i64, U256)> {
    let init = obj(lp, "initializationExpression")?;
    match nt(init) {
        "VariableDeclarationStatement" => {
            let ds = arr(init, "declarations");
            if ds.len() != 1 || !is_uint256_local(Some(&ds[0])) {
                return None;
            }
            let n = match obj(init, "initialValue") {
                None => U256::ZERO,
                Some(v) => number(v)?,
            };
            Some((int(&ds[0], "id")?, n))
        }
        "ExpressionStatement" => {
            let a = obj(init, "expression")?;
            if nt(a) != "Assignment" || s(a, "operator") != "=" {
                return None;
            }
            let cid = ident(obj(a, "leftHandSide")?)?;
            let n = number(obj(a, "rightHandSide")?)?;
            let decl = walk(holder)
                .into_iter()
                .find(|d| nt(d) == "VariableDeclaration" && int(d, "id") == Some(cid));
            is_uint256_local(decl).then_some((cid, n))
        }
        _ => None,
    }
}

/// The counter's step: `+ n` (true) or `- n` (false).
fn step(lp: &Value, cid: i64) -> Option<(bool, U256)> {
    let e = obj(lp, "loopExpression").filter(|e| nt(e) == "ExpressionStatement")?;
    let e = obj(e, "expression")?;
    match nt(e) {
        "UnaryOperation" if obj(e, "subExpression").and_then(ident) == Some(cid) => {
            match s(e, "operator") {
                "++" => Some((true, U256::from(1))),
                "--" => Some((false, U256::from(1))),
                _ => None,
            }
        }
        "Assignment" if obj(e, "leftHandSide").and_then(ident) == Some(cid) => {
            let n = number(obj(e, "rightHandSide")?)?;
            match s(e, "operator") {
                "+=" => Some((true, n)),
                "-=" => Some((false, n)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn assigns(body: &Value, cid: i64) -> bool {
    walk(body).into_iter().any(|n| match nt(n) {
        "Assignment" => obj(n, "leftHandSide").and_then(ident) == Some(cid),
        "UnaryOperation" => {
            matches!(s(n, "operator"), "++" | "--" | "delete")
                && obj(n, "subExpression").and_then(ident) == Some(cid)
        }
        _ => false,
    })
}

fn flip(op: &str) -> &str {
    match op {
        "<" => ">",
        "<=" => ">=",
        ">" => "<",
        ">=" => "<=",
        o => o,
    }
}

fn holds(op: &str, a: U256, b: U256) -> bool {
    match op {
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        ">=" => a >= b,
        _ => a != b,
    }
}

/// The iterations of a for loop on every call, when its count is closed and at most the budget.
pub(super) fn trip_count(lp: &Value, holder: &Value, env: &FxHashMap<i64, U256>) -> Option<u64> {
    if nt(lp) != "ForStatement" {
        return None;
    }
    let null = Value::Null;
    let body = obj(lp, "body").unwrap_or(&null);
    if walk(body).into_iter().any(|n| matches!(nt(n), "Break" | "Continue")) {
        return None;
    }
    let (cid, mut v) = counter_init(lp, holder)?;
    let cond = obj(lp, "condition").filter(|c| nt(c) == "BinaryOperation")?;
    let mut op = s(cond, "operator");
    if !matches!(op, "<" | "<=" | ">" | ">=" | "!=") {
        return None;
    }
    let bound = if obj(cond, "leftExpression").and_then(ident) == Some(cid) {
        word(obj(cond, "rightExpression"), env)
    } else if obj(cond, "rightExpression").and_then(ident) == Some(cid) {
        op = flip(op);
        word(obj(cond, "leftExpression"), env)
    } else {
        return None;
    };
    let (up, by) = step(lp, cid)?;
    let bound = bound?;
    if assigns(body, cid) {
        return None;
    }
    let mut n = 0;
    while holds(op, v, bound) {
        n += 1;
        v = if up { v.checked_add(by)? } else { v.checked_sub(by)? };
        if n > UNROLL_BUDGET {
            return None;
        }
    }
    Some(n)
}

/// Each invocation of a modifier in `lin` as its parameters' literal words; `None` when one
/// passes a word that is not a literal.
fn modifier_envs(m: &Value, lin: &[&Value]) -> Option<Vec<FxHashMap<i64, U256>>> {
    let params: Vec<i64> = obj(m, "parameters")
        .map_or(&[][..], |p| arr(p, "parameters"))
        .iter()
        .filter_map(|p| int(p, "id"))
        .collect();
    let mut envs = Vec::new();
    for c in lin {
        for f in nodes(c).filter(|n| nt(n) == "FunctionDefinition") {
            for inv in arr(f, "modifiers") {
                if obj(inv, "modifierName").and_then(|n| int(n, "referencedDeclaration"))
                    != int(m, "id")
                {
                    continue;
                }
                let args = arr(inv, "arguments");
                if args.len() != params.len() {
                    return None;
                }
                let words: Option<Vec<U256>> = args.iter().map(number).collect();
                envs.push(params.iter().copied().zip(words?).collect());
            }
        }
    }
    Some(envs)
}

/// The loops of `lin`'s functions and modifiers whose trip count is closed on every invocation,
/// with the most iterations.
pub(super) fn unrolled(lin: &[&Value]) -> FxHashMap<usize, u64> {
    let mut out = FxHashMap::default();
    for c in lin {
        for holder in nodes(c).filter(|n| is_callable(n)) {
            let envs = if nt(holder) == "ModifierDefinition" {
                match modifier_envs(holder, lin) {
                    Some(envs) => envs,
                    None => continue,
                }
            } else {
                vec![FxHashMap::default()]
            };
            let Some(body) = obj(holder, "body") else { continue };
            for lp in walk(body).into_iter().filter(|n| is_loop(n)) {
                let counts: Vec<Option<u64>> =
                    envs.iter().map(|env| trip_count(lp, holder, env)).collect();
                let counts = if counts.is_empty() { vec![None] } else { counts };
                if let Some(counts) = counts.into_iter().collect::<Option<Vec<u64>>>() {
                    out.insert(key(lp), counts.into_iter().max().unwrap_or(0));
                }
            }
        }
    }
    out
}

/// A for loop's counter: an unsigned local set by its initialization, stepped by one by its
/// update and compared with a limit by its condition.
pub(super) fn counter(
    cx: &Cx<'_>,
    lp: &Value,
    holder: &Value,
    slots: &FxHashMap<i64, U256>,
    checked: bool,
) -> Option<Counter> {
    if nt(lp) != "ForStatement" {
        return None;
    }
    let init = obj(lp, "initializationExpression")?;
    let (vid, var, bits, start) = match nt(init) {
        "VariableDeclarationStatement" => {
            let ds = arr(init, "declarations");
            let d = (ds.len() == 1).then(|| &ds[0]).filter(|d| d.is_object())?;
            let start = obj(init, "initialValue");
            (int(d, "id")?, s(d, "name"), uint_bits(ty(d))?, start)
        }
        "ExpressionStatement" => {
            let a = obj(init, "expression")
                .filter(|a| nt(a) == "Assignment" && s(a, "operator") == "=")?;
            let lhs = obj(a, "leftHandSide").filter(|l| nt(l) == "Identifier")?;
            (
                int(lhs, "referencedDeclaration")?,
                s(lhs, "name"),
                uint_bits(ty(lhs))?,
                obj(a, "rightHandSide"),
            )
        }
        _ => return None,
    };
    let bound = |e: &Value| -> Bound {
        if let Some(n) = number(e) {
            return Bound::Literal(Int::from(n));
        }
        if let Some(r) = ident(e) {
            let params = obj(holder, "parameters").map_or(&[][..], |p| arr(p, "parameters"));
            if let Some(i) = params.iter().position(|p| int(p, "id") == Some(r)) {
                return Bound::Arg(i as u32);
            }
            if let Some(&slot) = slots.get(&r) {
                return Bound::Slot(Int::from(slot));
            }
        }
        Bound::Other(cx.text(e).to_string())
    };
    let init = start.map_or(Bound::Literal(Int::from(0u8)), bound);
    let e = obj(lp, "loopExpression").and_then(|e| obj(e, "expression"))?;
    let step = match (nt(e), s(e, "operator")) {
        ("UnaryOperation", "++") if obj(e, "subExpression").and_then(ident) == Some(vid) => {
            Step::Increment
        }
        ("UnaryOperation", "--") if obj(e, "subExpression").and_then(ident) == Some(vid) => {
            Step::Decrement
        }
        ("Assignment", op @ ("+=" | "-="))
            if obj(e, "leftHandSide").and_then(ident) == Some(vid)
                && obj(e, "rightHandSide").and_then(number) == Some(U256::from(1)) =>
        {
            if op == "+=" { Step::Increment } else { Step::Decrement }
        }
        _ => return None,
    };
    let c = obj(lp, "condition").filter(|c| nt(c) == "BinaryOperation")?;
    let (mut op, lhs, rhs) =
        (s(c, "operator"), obj(c, "leftExpression")?, obj(c, "rightExpression")?);
    let limit = if ident(lhs) == Some(vid) {
        rhs
    } else if ident(rhs) == Some(vid) {
        op = flip(op);
        lhs
    } else {
        return None;
    };
    let cmp = match op {
        "<" => Cmp::Lt,
        "<=" => Cmp::Le,
        "!=" => Cmp::Ne,
        ">" => Cmp::Gt,
        ">=" => Cmp::Ge,
        _ => return None,
    };
    Some(Counter { var: var.to_string(), bits, init, step, cmp, limit: bound(limit), checked })
}
