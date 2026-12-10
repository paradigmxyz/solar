//! The interface and source facts of one contract.

use super::{analysis::*, *};

/// An ABI parameter outside the static word model: the feature and why.
type Why = (&'static str, String);

/// The tags the driver reads an entry point's specification from (`specified`, `succeeds` and
/// their clauses).
const SPEC_TAGS: [&str; 4] =
    ["custom:ensures", "custom:requires", "custom:succeeds-if", "custom:succeeds_if"];

const DYNAMIC: &str = "ABI types: dynamic parameter";
const NESTED: &str = "ABI types: nested dynamic type";

fn abi_dynamic(t: &str) -> bool {
    if matches!(t, "bytes" | "string") || t.ends_with("[]") {
        return true;
    }
    split_array(t).is_some_and(|(inner, _)| abi_dynamic(inner))
}

/// `T[k]` or `T[]` as (`T`, `k` or `""`).
fn split_array(t: &str) -> Option<(&str, &str)> {
    let t = t.strip_suffix(']')?;
    let open = t.rfind('[')?;
    let len = &t[open + 1..];
    len.bytes().all(|b| b.is_ascii_digit()).then(|| (&t[..open], len))
}

fn has_dynamic(p: &Value) -> bool {
    arr(p, "components").iter().any(|c| {
        let t = s(c, "type");
        abi_dynamic(t) || (t.starts_with("tuple") && has_dynamic(c))
    })
}

/// The word of a one-word ABI parameter.
fn param_of(p: &Value, enums: &FxHashMap<String, u16>) -> Option<WordType> {
    let (t, it) = (s(p, "type"), s(p, "internalType"));
    if let Some(e) = it.strip_prefix("enum ") {
        return enums.get(e).map(|&count| WordType::Enum { count });
    }
    match t {
        "bool" => return Some(WordType::Bool),
        "address" => return Some(WordType::Uint { bits: 160 }),
        _ => {}
    }
    let (signed, rest) = match t.strip_prefix("uint") {
        Some(rest) => (false, rest),
        None => (true, t.strip_prefix("int")?),
    };
    let bits = if rest.is_empty() { 256 } else { rest.parse().ok()? };
    Some(if signed { WordType::Int { bits } } else { WordType::Uint { bits } })
}

/// The head words of a static ABI parameter in calldata order, or why it is outside the model,
/// and the words even then for `bytesN` below 32 bytes. A `bytesN` below 32 bytes is in the model
/// only as a whole parameter (`top`): the generic stage checks its low bytes as solar does; inside
/// an array or a struct, and as a result, it stays refused.
fn static_words(
    p: &Value,
    enums: &FxHashMap<String, u16>,
    top: bool,
) -> (Option<Vec<WordType>>, Option<Why>) {
    let (t, it) = (s(p, "type"), s(p, "internalType"));
    let shown = if it.is_empty() { t } else { it };
    if let Some((inner, len)) = split_array(t) {
        if len.is_empty() {
            if abi_dynamic(inner) || (inner.starts_with("tuple") && has_dynamic(p)) {
                return (None, Some((NESTED, format!("`{shown}`: an array of a dynamic type"))));
            }
            return (
                None,
                Some((DYNAMIC, format!("`{shown}`: a dynamic array (calldata of any length)"))),
            );
        }
        let mut q = p.clone();
        q["type"] = Value::from(inner);
        q["internalType"] = Value::from(if it.is_empty() {
            String::new()
        } else {
            split_array(it).map_or(it, |(i, _)| i).to_string()
        });
        let (ws, why) = static_words(&q, enums, false);
        let ws = ws.map(|ws| {
            let k: usize = len.parse().unwrap_or(0);
            (0..k).flat_map(|_| ws.iter().cloned()).collect::<Vec<_>>()
        });
        return match why {
            Some((DYNAMIC | NESTED, _)) => {
                (None, Some((NESTED, format!("`{shown}`: a fixed-size array of a dynamic type"))))
            }
            why => (ws, why),
        };
    }
    if t == "tuple" {
        let mut out = Vec::new();
        let mut first = None;
        for c in arr(p, "components") {
            let (ws, why) = static_words(c, enums, false);
            if let Some((DYNAMIC | NESTED, _)) = why {
                return (
                    None,
                    Some((
                        NESTED,
                        format!("`{shown}`: a struct with a dynamic member `{}`", s(c, "name")),
                    )),
                );
            }
            match ws {
                Some(ws) => out.extend(ws),
                None => return (None, why),
            }
            first = first.or(why);
        }
        if out.is_empty() {
            return (None, Some(("ABI types", format!("`{shown}`: an empty struct"))));
        }
        return (Some(out), first);
    }
    if matches!(t, "bytes" | "string") {
        return (None, Some((DYNAMIC, format!("`{t}`: a dynamic type (calldata of any length)"))));
    }
    if let Some(n) = t.strip_prefix("bytes").and_then(|n| n.parse::<u8>().ok()) {
        if n == 32 {
            return (Some(vec![WordType::Uint { bits: 256 }]), None);
        }
        if top && (1..32).contains(&n) {
            return (Some(vec![WordType::FixedBytes { bytes: n }]), None);
        }
        return (
            Some(vec![WordType::FixedBytes { bytes: n }]),
            Some((
                "ABI types: bytesN below 32 bytes",
                format!("`{t}`: a left-aligned word, which Abi.Param does not model"),
            )),
        );
    }
    match param_of(p, enums) {
        Some(w) => (Some(vec![w]), None),
        None => (None, Some(("ABI types", format!("`{shown}`: outside the ABI model")))),
    }
}

/// Why an ABI result is outside the model: a static type, or `bytes` or `string`.
fn return_why(p: &Value, enums: &FxHashMap<String, u16>) -> Option<Why> {
    if matches!(s(p, "type"), "bytes" | "string") {
        return None;
    }
    match static_words(p, enums, false).1? {
        (DYNAMIC, why) => Some((
            "ABI types: dynamic return",
            why.replace("calldata of any length", "returndata of any length"),
        )),
        why => Some(why),
    }
}

/// The canonical type of an ABI parameter in a signature.
fn abi_canon(p: &Value) -> String {
    let t = s(p, "type");
    match t.strip_prefix("tuple") {
        Some(rest) => {
            let inner: Vec<String> = arr(p, "components").iter().map(abi_canon).collect();
            format!("({}){rest}", inner.join(","))
        }
        None => t.to_string(),
    }
}

fn signature(e: &Value) -> String {
    let inputs: Vec<String> = arr(e, "inputs").iter().map(abi_canon).collect();
    format!("{}({})", s(e, "name"), inputs.join(","))
}

/// The signature solc selects a library's function by (`FunctionType::externalSignature`): a
/// struct parameter is its canonical name (`L.S`, `L.S[2]`) where the ABI has its tuple; the
/// ABI already writes a library's other parameters (`L.E`, `I`, `function`) as it does.
fn library_signature(e: &Value) -> String {
    let inputs: Vec<String> = arr(e, "inputs")
        .iter()
        .map(|p| match s(p, "internalType").strip_prefix("struct ") {
            Some(name) if s(p, "type").starts_with("tuple") => name.to_string(),
            _ => abi_canon(p),
        })
        .collect();
    format!("{}({})", s(e, "name"), inputs.join(","))
}

fn selector(sig: &str) -> u32 {
    let h = keccak256(sig.as_bytes());
    u32::from_be_bytes([h[0], h[1], h[2], h[3]])
}

fn mutability(m: &str) -> Mutability {
    match m {
        "pure" => Mutability::Pure,
        "view" => Mutability::View,
        "payable" => Mutability::Payable,
        _ => Mutability::Nonpayable,
    }
}

/// The NatSpec tags of a documented node: each `@tag` with its text (continuation lines joined
/// with a space) and where it is; text before any tag is `@notice`.
fn natspec(cx: &Cx<'_>, n: &Value) -> Vec<Tag> {
    let Some(doc) = obj(n, "documentation") else { return Vec::new() };
    let raw = cx.text(doc);
    let span = cx.span(doc);
    let mut tags: Vec<Tag> = Vec::new();
    let mut offset = 0usize;
    for line in raw.split_inclusive('\n') {
        let at = offset;
        offset += line.len();
        let body = line.trim_end();
        let content =
            body.trim_start().trim_start_matches("///").trim_start_matches("/**").trim_start();
        let content = content.trim_start_matches('*').trim_start();
        let content = content.strip_suffix("*/").unwrap_or(content).trim();
        if let Some(rest) = content.strip_prefix('@') {
            let (tag, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let start = span.start as usize + at + body.find('@').unwrap_or(0);
            tags.push(Tag {
                tag: tag.to_string(),
                text: text.trim().to_string(),
                span: Span {
                    start: start as u32,
                    end: (span.start as usize + at + body.len()) as u32,
                    ..at_line(&span, raw, at, body)
                },
            });
        } else if !content.is_empty() {
            match tags.last_mut() {
                Some(t) => {
                    if !t.text.is_empty() {
                        t.text.push(' ');
                    }
                    t.text.push_str(content);
                    t.span.end = (span.start as usize + at + body.len()) as u32;
                }
                None => {
                    let start = span.start as usize + at + (body.len() - body.trim_start().len());
                    tags.push(Tag {
                        tag: "notice".into(),
                        text: content.to_string(),
                        span: Span {
                            start: start as u32,
                            end: (span.start as usize + at + body.len()) as u32,
                            ..at_line(&span, raw, at, body)
                        },
                    });
                }
            }
        }
    }
    tags
}

/// The line and column of the first non-blank character of a documentation line.
fn at_line(doc: &Span, raw: &str, at: usize, body: &str) -> Span {
    let lines = raw[..at].matches('\n').count() as u32;
    let lead = body.find('@').unwrap_or(body.len() - body.trim_start().len());
    let column = if lines == 0 {
        doc.column + body[..lead].chars().count() as u32
    } else {
        body[..lead].chars().count() as u32 + 1
    };
    Span { file: doc.file.clone(), start: 0, end: 0, line: doc.line + lines, column }
}

fn doc_text(n: &Value) -> &str {
    match n.get("documentation") {
        Some(Value::Object(_)) => s(&n["documentation"], "text"),
        Some(Value::String(t)) => t,
        _ => "",
    }
}

/// A base's `@return` text `content`, the `n`th of its tags, copied to a callable with the
/// results `returns`, as solc's `copyMissingTags` renames it: a text whose first word is not the
/// callable's result name starts with that name instead, in place of the base's result name (kept
/// as text when the base's result is unnamed).
fn renamed_return(content: &str, n: usize, returns: &[&str], base_returns: &[&str]) -> String {
    let end = content.find([' ', '\t']);
    let Some(&name) = returns.get(n) else { return content.to_string() };
    if content[..end.unwrap_or(content.len())] == *name {
        return content.to_string();
    }
    let rest = match end {
        Some(end) if !base_returns.get(n).is_some_and(|r| r.is_empty()) => &content[end + 1..],
        _ => content,
    };
    if name.is_empty() { rest.to_string() } else { format!("{name} {rest}") }
}

/// The names of a callable's parameters (`parameters`) or results (`returnParameters`).
fn param_names<'v>(n: &'v Value, list: &str) -> Vec<&'v str> {
    obj(n, list).map_or(&[][..], |p| arr(p, "parameters")).iter().map(|p| s(p, "name")).collect()
}

/// What a Yul block runs: its builtins, control statements and the Solidity names it reads.
fn yul_detail(n: &Value) -> String {
    let null = Value::Null;
    let yul = obj(n, "AST").unwrap_or(&null);
    let nodes = walk(yul);
    let own: FxHashSet<&str> =
        nodes.iter().filter(|y| nt(y) == "YulFunctionDefinition").map(|y| s(y, "name")).collect();
    let mut calls: Vec<&str> = Vec::new();
    let mut control: Vec<&str> = Vec::new();
    for y in &nodes {
        let k = nt(y);
        if k == "YulFunctionCall" {
            let f = obj(y, "functionName").map_or("", |f| s(f, "name"));
            if !f.is_empty() && !own.contains(f) && !calls.contains(&f) {
                calls.push(f);
            }
        } else if let Some(c) = match k {
            "YulSwitch" => Some("switch"),
            "YulForLoop" => Some("for"),
            "YulFunctionDefinition" => Some("function"),
            "YulLeave" => Some("leave"),
            "YulBreak" => Some("break"),
            "YulContinue" => Some("continue"),
            _ => None,
        } && !control.contains(&c)
        {
            control.push(c);
        }
    }
    let names: FxHashMap<&str, &str> = nodes
        .iter()
        .filter(|y| nt(y) == "YulIdentifier")
        .map(|y| (s(y, "src"), s(y, "name")))
        .collect();
    let mut refs: Vec<&str> = Vec::new();
    for r in arr(n, "externalReferences") {
        if let Some(&x) = names.get(s(r, "src"))
            && !x.is_empty()
            && !refs.contains(&x)
        {
            refs.push(x);
        }
    }
    let mut parts = Vec::new();
    if !calls.is_empty() {
        parts.push(format!("calls {}", calls.join(", ")));
    }
    if !control.is_empty() {
        parts.push(format!("statements {}", control.join(", ")));
    }
    if !refs.is_empty() {
        parts.push(format!("Solidity names {}", refs.join(", ")));
    }
    if parts.is_empty() { String::new() } else { format!(" (Yul: {})", parts.join("; ")) }
}

/// Why each constructor parameter is not a static word bound for every argument.
fn ctor_word_why(f: &Value) -> Vec<String> {
    let mut why = Vec::new();
    let params = obj(f, "parameters").map_or(&[][..], |p| arr(p, "parameters"));
    for q in params {
        let name = if s(q, "name").is_empty() { "_" } else { s(q, "name") };
        let t = ty(q);
        let null = Value::Null;
        let tn = obj(q, "typeName").unwrap_or(&null);
        let dynamic = format!(
            "parameter {name} of type {t}: a dynamic constructor argument; the deployment is stated for static word arguments only"
        );
        if nt(tn) == "ElementaryTypeName"
            && matches!(q.get("storageLocation").and_then(Value::as_str), None | Some("default"))
        {
            let base = s(tn, "name");
            let uint = base.strip_prefix("uint").is_some_and(|b| {
                b.is_empty() || b.parse::<u16>().is_ok_and(|n| n % 8 == 0 && (8..=256).contains(&n))
            });
            if uint || matches!(base, "address" | "address payable") {
                continue;
            }
            if matches!(base, "bytes" | "string") {
                why.push(dynamic);
                continue;
            }
            why.push(format!("parameter {name} of type {t}: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); bool, intN and bytesN are not yet"));
            continue;
        }
        let kind = nt(tn);
        if kind == "ArrayTypeName" && tn.get("length").is_some_and(|l| !l.is_null()) {
            why.push(format!("parameter {name} of type {t}: a static array, not one static word (only uintN and address words are bound for every argument)"));
        } else if kind == "ArrayTypeName"
            || (kind == "ElementaryTypeName" && matches!(s(tn, "name"), "bytes" | "string"))
        {
            why.push(dynamic);
        } else if t.starts_with("struct ") {
            why.push(format!("parameter {name} of type {t}: a struct argument, not one static word (only uintN and address words are bound for every argument)"));
        } else {
            why.push(format!("parameter {name} of type {t}: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); enums, contract and function types are not yet"));
        }
    }
    why
}

pub(super) struct Facts<'c, 'a> {
    cx: &'c Cx<'a>,
    ast: &'a Value,
    cdef: &'a Value,
    lin: Vec<&'a Value>,
    slots: &'c FxHashMap<i64, U256>,
    enums: FxHashMap<String, u16>,
}

impl<'c, 'a> Facts<'c, 'a> {
    pub(super) fn new(
        cx: &'c Cx<'a>,
        ast: &'a Value,
        cdef: &'a Value,
        slots: &'c FxHashMap<i64, U256>,
    ) -> Self {
        let lin: Vec<&Value> = arr(cdef, "linearizedBaseContracts")
            .iter()
            .filter_map(|id| cx.by_id.get(&id.as_i64()?).copied())
            .collect();
        let lin = if lin.is_empty() { vec![cdef] } else { lin };
        // An enum by its name and its canonical name. A name two enum definitions of the closure
        // share names neither: the ABI's `enum E` does not say which, so its words are refused.
        let mut enums = FxHashMap::default();
        let mut owners: FxHashMap<String, FxHashSet<usize>> = FxHashMap::default();
        for &n in cx.by_id.values() {
            if nt(n) == "EnumDefinition" {
                let count = arr(n, "members").len() as u16;
                let canonical = s(n, "canonicalName");
                let canonical = if canonical.is_empty() { s(n, "name") } else { canonical };
                for name in [s(n, "name"), canonical] {
                    owners.entry(name.to_string()).or_default().insert(key(n));
                    enums.insert(name.to_string(), count);
                }
            }
        }
        enums.retain(|name, _| owners[name].len() == 1);
        Self { cx, ast, cdef, lin, slots, enums }
    }

    fn name(&self) -> String {
        s(self.cdef, "name").to_string()
    }

    /// The signature of an ABI function, which its selector hashes.
    fn function_signature(&self, e: &Value) -> String {
        if s(self.cdef, "contractKind") == "library" { library_signature(e) } else { signature(e) }
    }

    fn params(&self, ps: &[Value]) -> Vec<Param> {
        ps.iter()
            .map(|p| Param {
                name: s(p, "name").to_string(),
                abi_type: abi_canon(p),
                words: if abi_dynamic(s(p, "type"))
                    || (s(p, "type").starts_with("tuple") && has_dynamic(p))
                {
                    None
                } else {
                    static_words(p, &self.enums, true).0
                },
            })
            .collect()
    }

    /// The definition a selector dispatches to, the most derived in the linearization, with the
    /// contract declaring it.
    fn entry(&self, sel: u32) -> Option<(&'a Value, &'a Value)> {
        let hex = format!("{sel:08x}");
        self.lin.iter().find_map(|c| {
            nodes(c)
                .find(|n| {
                    (nt(n) == "FunctionDefinition" && s(n, "kind") == "function"
                        || nt(n) == "VariableDeclaration")
                        && s(n, "functionSelector") == hex
                })
                .map(|n| (n, *c))
        })
    }

    /// An entry point's NatSpec: the tags of `def` as solc resolves them ([`Self::doc_resolved`]),
    /// except that its specification tags ([`SPEC_TAGS`]) are those the driver reads: the own tags
    /// of the most derived function definition with the selector in the linearization. For a
    /// function those are its own (solc copies no `@custom:` tag either); a getter has none of its
    /// own, only those of a base function it overrides.
    fn entry_natspec(&self, def: &Value, sel: u32, returns: &[&str]) -> Vec<Tag> {
        let tags = self.doc_resolved(def, returns);
        if nt(def) != "VariableDeclaration" {
            return tags;
        }
        let hex = format!("{sel:08x}");
        let spec = self
            .lin
            .iter()
            .flat_map(|c| nodes(c))
            .find(|n| {
                nt(n) == "FunctionDefinition"
                    && s(n, "kind") == "function"
                    && s(n, "functionSelector") == hex
            })
            .map(|f| natspec(self.cx, f))
            .unwrap_or_default();
        let is_spec = |t: &Tag| SPEC_TAGS.contains(&t.tag.as_str());
        tags.into_iter().filter(|t| !is_spec(t)).chain(spec.into_iter().filter(is_spec)).collect()
    }

    /// A function's or getter's NatSpec as solc's `DocStringAnalyser` resolves it for userdoc and
    /// devdoc (`handleCallable`, `copyMissingTags`): its own tags, then those of one base
    /// function, itself resolved: the one its `@inheritdoc` names, found through the functions it
    /// overrides and theirs (`findBaseCallable`), or, when it has no tags, the one function it
    /// overrides, with the same parameter names unless it is a getter. A base's tag is copied only
    /// when `n` has no tag of its name and it is neither `@inheritdoc` nor `@custom:`, and a
    /// copied `@return` is renamed after `n`'s results `returns`.
    fn doc_resolved(&self, n: &Value, returns: &[&str]) -> Vec<Tag> {
        let mut tags = natspec(self.cx, n);
        let bases = self.base_functions(n);
        let base = match tags.iter().find(|t| t.tag == "inheritdoc") {
            // NOTE: the contract is named by the last part of its path, so an import alias of the
            // contract itself is not followed.
            Some(t) => self.inherited_base(&bases, t.text.rsplit('.').next().unwrap_or("")),
            None if tags.is_empty()
                && bases.len() == 1
                && (nt(n) == "VariableDeclaration"
                    || param_names(n, "parameters") == param_names(bases[0], "parameters")) =>
            {
                Some(bases[0])
            }
            None => None,
        };
        let Some(base) = base else { return tags };
        let base_returns = param_names(base, "returnParameters");
        let own: FxHashSet<String> = tags.iter().map(|t| t.tag.clone()).collect();
        let mut counts: FxHashMap<String, usize> = FxHashMap::default();
        for mut t in self.doc_resolved(base, &base_returns) {
            if t.tag == "inheritdoc" || t.tag.starts_with("custom") || own.contains(&t.tag) {
                continue;
            }
            let count = counts.entry(t.tag.clone()).or_default();
            if t.tag == "return" {
                t.text = renamed_return(&t.text, *count, returns, &base_returns);
            }
            *count += 1;
            tags.push(t);
        }
        tags
    }

    /// The functions a function or getter overrides directly.
    fn base_functions(&self, n: &Value) -> Vec<&'a Value> {
        arr(n, "baseFunctions")
            .iter()
            .filter_map(|id| self.cx.by_id.get(&id.as_i64()?).copied())
            .collect()
    }

    /// The first of `bases`, or of the functions they override, declared in `contract`.
    fn inherited_base(&self, bases: &[&'a Value], contract: &str) -> Option<&'a Value> {
        bases.iter().find_map(|&b| {
            let home = int(b, "scope").and_then(|id| self.cx.by_id.get(&id));
            if home.is_some_and(|c| s(c, "name") == contract) {
                return Some(b);
            }
            self.inherited_base(&self.base_functions(b), contract)
        })
    }

    pub(super) fn interface(
        &mut self,
        abi: &Value,
        storage: &[solar_sema::output::StorageLayoutEntry],
    ) -> Interface {
        let items = abi.as_array().map_or(&[][..], Vec::as_slice);
        let mut functions = Vec::new();
        for e in items.iter().filter(|e| s(e, "type") == "function") {
            let sig = self.function_signature(e);
            let sel = selector(&sig);
            let (def, home) = self.entry(sel).unwrap_or((self.cdef, self.cdef));
            let returns: Vec<&str> = arr(e, "outputs").iter().map(|p| s(p, "name")).collect();
            functions.push(Function {
                name: s(e, "name").to_string(),
                signature: sig,
                selector: sel,
                kind: if nt(def) == "VariableDeclaration" {
                    EntryKind::Getter
                } else {
                    EntryKind::Function
                },
                inputs: self.params(arr(e, "inputs")),
                outputs: self.params(arr(e, "outputs")),
                mutability: mutability(s(e, "stateMutability")),
                declared_in: s(home, "name").to_string(),
                natspec: self.entry_natspec(def, sel, &returns),
                span: self.cx.span(def),
            });
        }
        functions.sort_by_key(|f| f.selector);
        let events = items
            .iter()
            .filter(|e| s(e, "type") == "event")
            .map(|e| {
                let sig = signature(e);
                let anonymous = e.get("anonymous").and_then(Value::as_bool) == Some(true);
                let topic = (!anonymous)
                    .then(|| Word::from(U256::from_be_bytes(keccak256(sig.as_bytes()).0)));
                Event { signature: sig, topic }
            })
            .collect();
        let ctor_def = nodes(self.cdef)
            .find(|n| nt(n) == "FunctionDefinition" && s(n, "kind") == "constructor");
        let constructor =
            items.iter().find(|e| s(e, "type") == "constructor").map(|e| Constructor {
                inputs: self.params(arr(e, "inputs")),
                payable: s(e, "stateMutability") == "payable",
                natspec: ctor_def.map(|d| natspec(self.cx, d)).unwrap_or_default(),
            });
        let fallback = items
            .iter()
            .find(|e| s(e, "type") == "fallback")
            .map(|e| mutability(s(e, "stateMutability")));
        let receive = items.iter().any(|e| s(e, "type") == "receive");
        let mut immutables = Vec::new();
        for c in self.lin.iter().rev() {
            for v in nodes(c) {
                if nt(v) == "VariableDeclaration"
                    && s(v, "mutability") == "immutable"
                    && !s(v, "name").is_empty()
                {
                    immutables.push(Immutable {
                        id: immutables.len() as u32,
                        name: s(v, "name").to_string(),
                        abi_type: ty(v).to_string(),
                    });
                }
            }
        }
        let storage = storage
            .iter()
            .map(|e| StorageVar {
                name: e.label.clone(),
                slot: e.slot.parse::<Int>().unwrap_or_else(|_| Int::from(0u8)),
                offset: e.offset as u32,
                ty: e.r#type.clone(),
                declared_in: self
                    .cx
                    .by_id
                    .get(&(e.ast_id as i64))
                    .and_then(|v| self.lin.iter().find(|c| nodes(c).any(|n| key(n) == key(v))))
                    .map_or_else(
                        || e.contract.rsplit(':').next().unwrap_or("").to_string(),
                        |c| s(c, "name").to_string(),
                    ),
            })
            .collect();
        Interface {
            contract: self.name(),
            concrete: s(self.cdef, "contractKind") == "contract"
                && self.cdef.get("abstract").and_then(Value::as_bool) != Some(true),
            functions,
            events,
            constructor,
            fallback,
            receive,
            immutables,
            storage,
            linearization: self.lin.iter().map(|c| s(c, "name").to_string()).collect(),
            natspec: natspec(self.cx, self.cdef),
        }
    }

    pub(super) fn source_facts(&mut self, abi: &Value) -> SourceFacts {
        let cx = self.cx;
        let lin = self.lin.clone();
        let mut features: Vec<Feature> = super::language::features(cx);
        let mut block = |feature: &str, n: &Value, detail: String, creation: bool| {
            features.push(Feature {
                feature: feature.to_string(),
                span: cx.span(n),
                detail,
                creation_only: creation,
            });
        };
        for n in nodes(self.ast).filter(|n| nt(n) == "ImportDirective") {
            block("imports", n, "the source imports other files; the driver takes one self-contained file and never flattens (a frozen import closure is not supported yet)".into(), false);
        }
        // The order the Lean frontend flattens the contract by, which finds bases by name: a base
        // the closure does not hold, or a contract of the order whose name another contract of the
        // closure shares, is refused as the driver's envelope refuses it (generic.py
        // linearization), and only the contract's own code is read after it.
        let lin = match linearization_why(cx, self.cdef, &lin) {
            Some(why) => {
                block("inheritance", self.cdef, why, false);
                vec![self.cdef]
            }
            None => lin,
        };
        let lin_ids: FxHashSet<i64> = lin.iter().filter_map(|c| int(c, "id")).collect();
        for c in &lin {
            for spec in arr(c, "baseContracts") {
                if py_truthy(spec.get("arguments")) {
                    let base = obj(spec, "baseName").map_or("", |b| s(b, "name"));
                    block(
                        "inheritance: base constructor arguments",
                        spec,
                        format!(
                            "{} passes arguments to the base constructor {base}: base constructor arguments are not handled yet",
                            s(c, "name")
                        ),
                        true,
                    );
                }
            }
            for f in
                nodes(c).filter(|n| nt(n) == "FunctionDefinition" && s(n, "kind") == "constructor")
            {
                for m in arr(f, "modifiers") {
                    let name = obj(m, "modifierName");
                    let r = name.and_then(|n| int(n, "referencedDeclaration"));
                    let mname = name.map_or("", |n| s(n, "name"));
                    if s(m, "kind") == "baseConstructorSpecifier"
                        || r.is_some_and(|r| lin_ids.contains(&r))
                    {
                        if py_truthy(m.get("arguments")) {
                            block(
                                "inheritance: base constructor arguments",
                                m,
                                format!(
                                    "{}'s constructor passes arguments to the base constructor {mname}: base constructor arguments are not handled yet",
                                    s(c, "name")
                                ),
                                true,
                            );
                        }
                    } else if key(c) != key(self.cdef) {
                        block(
                            "inheritance: modifier on a base constructor",
                            m,
                            format!(
                                "the constructor of base {} has the modifier {mname}: modifiers on base constructors are not handled",
                                s(c, "name")
                            ),
                            true,
                        );
                    }
                }
            }
        }
        let (inline, delegate) = sibling_code(&cx.units, &lin);
        for (call, lib, f) in &delegate {
            block(
                "external call",
                call,
                format!(
                    "{lib}.{f} is a public library function: the call runs the deployed library {lib} by DELEGATECALL, a sibling's code outside the certified contract"
                ),
                false,
            );
        }
        let inline_defs: Vec<&Value> = inline.iter().map(|&(n, _)| n).collect();
        let own: FxHashSet<i64> =
            lin.iter().flat_map(|c| walk(c)).filter_map(|n| int(n, "id")).collect();
        let mut loop_why: FxHashMap<usize, (String, Option<String>)> = FxHashMap::default();
        for c in &lin {
            for (lp, f, why) in loop_shapes(c) {
                loop_why.insert(key(lp), (callable_name(f).to_string(), why));
            }
        }
        for &(node, unit) in &inline {
            let prefix = unit.map_or(String::new(), |u| format!("{}.", s(u, "name")));
            for n in walk(node).into_iter().filter(|n| is_loop(n)) {
                loop_why.insert(key(n), (format!("{prefix}{}", s(node, "name")), Some("a loop in inlined library or free function code, which the loop cut hook does not read".into())));
            }
        }
        let (creation, creation_unresolved) = creation_reach(&lin, &inline_defs);
        let creation_loops = creation_only_loops(&lin, &inline_defs);
        let unroll = unrolled(&lin);
        let all: Vec<&Value> = lin.iter().chain(&inline_defs).flat_map(|c| walk(c)).collect();
        super::environment::reads(&all)
            .into_iter()
            .for_each(|(n, why)| block("environment", n, why, false));
        let runtime_loops: Vec<usize> = all
            .iter()
            .filter(|n| is_loop(n) && !creation_loops.contains(&key(n)))
            .map(|n| key(n))
            .collect();
        let unroll_all =
            !runtime_loops.is_empty() && runtime_loops.iter().all(|k| unroll.contains_key(k));
        let (runtime_nodes, runtime_unresolved) = runtime_reach(&lin, &inline_defs);
        let salted = salted_news(&all);
        let mut ctor_ok = None;
        for &n in &all {
            let t = nt(n);
            match t {
                "InlineAssembly" => block(
                    "inline assembly",
                    n,
                    format!(
                        "assembly blocks have no SolidCore source semantics here{}",
                        yul_detail(n)
                    ),
                    false,
                ),
                "TryStatement" => {
                    block("external call", n, "try/catch makes an external call".into(), false)
                }
                "NewExpression" => {
                    // Never creation-only, as the driver's envelope: the reachability walk can
                    // resolve a non-virtual call to a same-signature declaration, so it cannot show
                    // that only the constructor creates.
                    let creation_only = false;
                    let new = NewExpression::decode(n);
                    match new.as_ref().and_then(NewExpression::allocated) {
                        Some(what) => block(
                            "memory allocation",
                            n,
                            format!("new {what} allocates memory; it creates no contract"),
                            creation_only,
                        ),
                        None => {
                            let child = new.as_ref().map_or("an unknown type", |e| e.created());
                            let detail = if new.as_ref().is_some_and(|e| salted.contains(&e.id)) {
                                format!("new {child}{{salt: ...}} creates a contract (CREATE2)")
                            } else {
                                format!("new {child} creates a contract (CREATE)")
                            };
                            block("contract creation", n, detail, creation_only)
                        }
                    }
                }
                _ if is_loop(n) && (creation_loops.contains(&key(n)) || unroll_all) => {}
                _ if is_loop(n) => {
                    let (fname, why) = loop_why.get(&key(n)).cloned().unwrap_or_else(|| {
                        (String::new(), Some("a loop outside every function".into()))
                    });
                    let detail = match why {
                        Some(why) => {
                            format!("{fname}: outside the source erasure's counted loop: {why}")
                        }
                        None if t == "WhileStatement" => format!(
                            "{fname}: a while loop, the while route's shape (eraseWhile through an invariant; bodyRuns_of_eraseWhile): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet"
                        ),
                        None => format!(
                            "{fname}: a counted for loop, the source erasure's shape (eraseLoopStmt; bodyRuns_of_eraseLoop): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet"
                        ),
                    };
                    let creation_only = !runtime_unresolved
                        && !creation_unresolved
                        && creation.contains(&key(n))
                        && !runtime_nodes.contains(&key(n))
                        && int(n, "id").is_some_and(|id| own.contains(&id));
                    block("loop", n, detail, creation_only);
                }
                "FunctionDefinition" => {
                    let kind = s(n, "kind");
                    if s(n, "stateMutability") == "payable" {
                        block(
                            "value transfer",
                            n,
                            format!("{kind} {} is payable", s(n, "name")),
                            kind == "constructor",
                        );
                    }
                    let has_params =
                        obj(n, "parameters").is_some_and(|p| !arr(p, "parameters").is_empty());
                    if kind == "constructor" && has_params {
                        let why = ctor_word_why(n);
                        if why.is_empty() {
                            ctor_ok = Some(n);
                        }
                        for w in why {
                            block("constructor parameters", n, w, true);
                        }
                    }
                    if matches!(kind, "receive" | "fallback") {
                        block(
                            "fallback",
                            n,
                            format!("{kind} function: calls outside the ABI's functions"),
                            false,
                        );
                    }
                }
                "MemberAccess" if matches!(s(n, "memberName"), "creationCode" | "runtimeCode") => {
                    block(
                        "contract creation",
                        n,
                        format!(
                            "type(...).{} embeds another contract's bytecode",
                            s(n, "memberName")
                        ),
                        false,
                    );
                }
                "MemberAccess"
                    if matches!(
                        s(n, "memberName"),
                        "call"
                            | "delegatecall"
                            | "staticcall"
                            | "transfer"
                            | "send"
                            | "code"
                            | "codehash"
                            | "balance"
                    ) =>
                {
                    let m = s(n, "memberName");
                    let feature = if matches!(m, "code" | "codehash" | "balance") {
                        "account read"
                    } else {
                        "external call"
                    };
                    block(feature, n, format!(".{m} on an address"), false);
                }
                "FunctionCall" => {
                    let null = Value::Null;
                    let e = obj(n, "expression").unwrap_or(&null);
                    let t = ty(e);
                    let r = int(e, "referencedDeclaration");
                    if t.contains(" external")
                        && (r.is_none_or(|r| !own.contains(&r)) || nt(e) == "MemberAccess")
                    {
                        let short: String = t.chars().take(80).collect();
                        block(
                            "external call",
                            n,
                            format!("a call of an external function ({short})"),
                            false,
                        );
                    }
                }
                "Identifier"
                    if matches!(s(n, "name"), "selfdestruct" | "gasleft" | "blockhash") =>
                {
                    block(
                        "environment",
                        n,
                        format!("{} is outside the source semantics' environment", s(n, "name")),
                        false,
                    );
                }
                _ => {}
            }
        }
        // Recursion.
        let variables: FxHashSet<i64> = cx
            .by_id
            .values()
            .filter(|n| nt(n) == "VariableDeclaration")
            .filter_map(|n| int(n, "id"))
            .collect();
        let (cycles, values) = recursion_cycles(&lin, &variables, &inline_defs);
        let mut recursion = Vec::new();
        for (names, call, _) in &cycles {
            let fns: Vec<&Value> = walk(self.cdef)
                .into_iter()
                .filter(|n| nt(n) == "FunctionDefinition" && s(n, "name") == names[0])
                .collect();
            let fns = if fns.is_empty() {
                cx.by_id
                    .values()
                    .copied()
                    .filter(|n| nt(n) == "FunctionDefinition" && s(n, "name") == names[0])
                    .collect()
            } else {
                fns
            };
            let doc = if fns.len() == 1 { doc_text(fns[0]) } else { "" };
            let decreases = decreases_measure(doc);
            recursion.push(Recursion {
                functions: names.clone(),
                decreases: decreases.clone(),
                span: cx.span(call),
            });
            if names.len() == 1 && decreases.is_some() {
                continue;
            }
            let detail = format!(
                "unsupported: {} can call {} {}",
                names.join(" and "),
                if names.len() == 1 { "itself" } else { "each other" },
                if names.len() > 1 {
                    "(only one function calling itself, with @custom:decreases, has cut points)"
                } else {
                    "(no @custom:decreases measure for its recursive call sites)"
                },
            );
            block("recursion", call, detail, false);
        }
        for call in values {
            block("recursion", call, "unsupported: a call through an internal function value, so the call graph is not known to be acyclic".into(), false);
        }
        // Spec clauses that read the environment, which the published statement fixes: every
        // `@custom:` line of the documentation of a contract, function or variable of the
        // linearization, as the driver reads them when the NatSpec is the specification.
        for n in lin.iter().flat_map(|c| walk(c)) {
            if !matches!(nt(n), "ContractDefinition" | "FunctionDefinition" | "VariableDeclaration")
            {
                continue;
            }
            for line in py_lines(doc_text(n)) {
                if !line.contains("@custom:") {
                    continue;
                }
                let Some(read) = env_read(line) else { continue };
                let clause: String = py_strip(line).chars().take(120).collect();
                block(
                    "environment",
                    n,
                    format!(
                        "a spec clause reads the environment ({read}), which the statement fixes: {clause}"
                    ),
                    false,
                );
            }
        }
        // The ABI.
        let items = abi.as_array().map_or(&[][..], Vec::as_slice);
        let mut any = false;
        for e in items.iter().filter(|e| s(e, "type") == "function") {
            any = true;
            let sig = self.function_signature(e);
            let at = self.entry(selector(&sig)).map_or(self.cdef, |(d, _)| d);
            for p in arr(e, "inputs") {
                if let (_, Some((f, why))) = static_words(p, &self.enums, true) {
                    block(f, at, format!("{sig}: parameter {why}"), false);
                }
            }
            for p in arr(e, "outputs") {
                if let Some((f, why)) = return_why(p, &self.enums) {
                    block(f, at, format!("{sig}: result {why}"), false);
                }
            }
        }
        if !any {
            block(
                "no functions",
                self.cdef,
                "the contract has no external functions".into(),
                false,
            );
        }
        if let Some(ctor) = ctor_ok {
            for v in nodes(self.cdef)
                .filter(|v| nt(v) == "VariableDeclaration" && s(v, "mutability") == "immutable")
            {
                block(
                    "constructor parameters",
                    ctor,
                    format!(
                        "immutable {} with constructor arguments: the runtime bytes the constructor deploys depend on the arguments, and the statement binds one runtime bytecode",
                        s(v, "name")
                    ),
                    false,
                );
            }
        }
        // Loops.
        let mut loops = Vec::new();
        let roots: Vec<(&Value, Option<&Value>)> = lin
            .iter()
            .flat_map(|c| nodes(c).filter(|n| is_callable(n)).map(move |f| (f, Some(*c))))
            .chain(inline.iter().copied())
            .collect();
        for (holder, unit) in roots {
            let Some(body) = obj(holder, "body") else { continue };
            let fname = match unit {
                Some(u) => format!("{}.{}", s(u, "name"), callable_name(holder)),
                None => callable_name(holder).to_string(),
            };
            // Each node with its depth, whether it is checked arithmetic, and the index in
            // `loops` of the innermost loop around it.
            let base = loops.len();
            let mut stack = vec![(body, 0u32, true, None)];
            let mut found = Vec::new();
            while let Some((n, depth, checked, parent)) = stack.pop() {
                let (inner, parent) = if is_loop(n) {
                    found.push((n, depth, checked, parent));
                    (depth + 1, Some((base + found.len() - 1) as u32))
                } else {
                    (depth, parent)
                };
                let checked = checked && nt(n) != "UncheckedBlock";
                if let Value::Object(map) = n {
                    let mut keys: Vec<_> = map.keys().collect();
                    keys.sort();
                    for k in keys.into_iter().rev() {
                        match &map[k] {
                            v @ Value::Object(_) => stack.push((v, inner, checked, parent)),
                            Value::Array(items) => stack.extend(
                                items
                                    .iter()
                                    .rev()
                                    .filter(|v| v.is_object())
                                    .map(|v| (v, inner, checked, parent)),
                            ),
                            _ => {}
                        }
                    }
                }
            }
            for (lp, depth, checked, parent) in found {
                let null = Value::Null;
                let body = obj(lp, "body").unwrap_or(&null);
                let update = obj(lp, "loopExpression").unwrap_or(&null);
                let condition = obj(lp, "condition").unwrap_or(&null);
                loops.push(SourceLoop {
                    function: fname.clone(),
                    kind: match nt(lp) {
                        "WhileStatement" => LoopKind::While,
                        "DoWhileStatement" => LoopKind::DoWhile,
                        _ => LoopKind::For,
                    },
                    span: cx.span(lp),
                    depth,
                    parent,
                    creation_only: creation_loops.contains(&key(lp)),
                    counter: counter(cx, lp, holder, self.slots, checked),
                    trip_count: unroll.get(&key(lp)).map(|&n| Int::from(n)),
                    body: body_words(&[body, update]),
                    exits: loop_exits(cx, &[condition, body, update]),
                    invariants: invariants(cx, lp),
                });
            }
        }
        SourceFacts { contract: self.name(), loops, recursion, features }
    }
}

/// The `@custom:invariant` texts of the `///` lines right above a loop.
fn invariants(cx: &Cx<'_>, lp: &Value) -> Vec<String> {
    let start = cx.span(lp).start as usize;
    let text = cx.source_text(lp);
    let before = text.get(..start).unwrap_or("");
    let mut lines: Vec<&str> = before.split('\n').collect();
    lines.pop();
    let mut out = Vec::new();
    for line in lines.iter().rev() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("///") else { break };
        if let Some(i) = rest.find("@custom:invariant") {
            let after = &rest[i + "@custom:invariant".len()..];
            if after.starts_with(char::is_whitespace) && !after.trim().is_empty() {
                out.push(after.trim().to_string());
            }
        }
    }
    out.reverse();
    out
}

/// Whether Python's `\s` (`str.isspace`) matches `c`: Unicode `White_Space` and the
/// separators U+001C to U+001F.
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Whether Python's `\w` matches `c`.
// NOTE: `str.isalnum` and Rust's alphanumeric classes differ on a few marks and letter numbers,
// which spec clauses do not use.
fn py_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `text` without leading and trailing whitespace, as Python's `str.strip` trims it.
fn py_strip(text: &str) -> &str {
    text.trim_matches(py_space)
}

/// The lines of `text`, split at every line boundary Python's `str.splitlines` splits at.
///
/// A `\r\n` gives an extra empty line, which no caller distinguishes from none.
fn py_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| {
        matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        )
    })
}

/// The first environment read in `line`, as the driver's
/// `\b(block\.\w+|tx\.\w+|gasleft|blockhash|chainid|basefee|coinbase|prevrandao)\b` finds it.
fn env_read(line: &str) -> Option<&str> {
    const MEMBERS: [&str; 2] = ["block.", "tx."];
    const NAMES: [&str; 6] =
        ["gasleft", "blockhash", "chainid", "basefee", "coinbase", "prevrandao"];
    let word_at = |i: usize| line[i..].chars().next().is_some_and(py_word);
    for (i, _) in line.char_indices() {
        // Every alternative starts with a word character, so `\b` holds where none precedes.
        if line[..i].chars().next_back().is_some_and(py_word) || !word_at(i) {
            continue;
        }
        let rest = &line[i..];
        for prefix in MEMBERS {
            if let Some(after) = rest.strip_prefix(prefix) {
                let len: usize =
                    after.chars().take_while(|&c| py_word(c)).map(char::len_utf8).sum();
                if len > 0 {
                    return Some(&rest[..prefix.len() + len]);
                }
            }
        }
        if let Some(name) = NAMES.iter().find(|n| rest.starts_with(**n) && !word_at(i + n.len())) {
            return Some(&rest[..name.len()]);
        }
    }
    None
}

/// The measure of a function's `@custom:decreases` clause, as the recursion route reads it
/// (`@custom:decreases\s+(\S[^\n]*)`, stripped): only the exact tag, followed by whitespace and a
/// measure, counts, so the driver's `@custom:decreases\s+\S` holds exactly when there is one.
fn decreases_measure(doc: &str) -> Option<String> {
    const TAG: &str = "@custom:decreases";
    doc.match_indices(TAG).find_map(|(i, _)| {
        let rest = &doc[i + TAG.len()..];
        let measure = rest.trim_start_matches(py_space);
        if measure.len() == rest.len() || measure.is_empty() {
            return None;
        }
        Some(py_strip(measure.split('\n').next().unwrap_or("")).to_string())
    })
}

/// Whether a JSON value is true as Python tests it: present and not null, false, zero or empty.
/// The driver tests a base constructor call's `arguments` so, and an empty call (`B()`) passes
/// none.
fn py_truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// A `NewExpression` of the solc AST JSON, decoded once: its id and the type it names. The AST
/// is an open schema (solc adds fields), so unknown fields are ignored; a node that does not
/// decode is a creation of an unknown type, so it stays refused under `contract creation`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewExpression {
    id: i64,
    type_name: AstTypeName,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AstTypeName {
    node_type: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    path_node: Option<AstPathNode>,
    #[serde(default)]
    type_descriptions: Option<AstTypeDescriptions>,
}

#[derive(serde::Deserialize)]
struct AstPathNode {
    #[serde(default)]
    name: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AstTypeDescriptions {
    #[serde(default)]
    type_string: Option<String>,
}

/// A `FunctionCallOptions` of the solc AST JSON: its option names and the id and kind of the
/// expression they apply to.
#[derive(serde::Deserialize)]
struct FunctionCallOptions {
    names: Vec<String>,
    expression: AstNodeHead,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AstNodeHead {
    id: i64,
    node_type: String,
}

impl NewExpression {
    fn decode(n: &Value) -> Option<Self> {
        serde::Deserialize::deserialize(n).ok()
    }

    /// The named type's type string, if solc gave one.
    fn type_string(&self) -> &str {
        self.type_name
            .type_descriptions
            .as_ref()
            .and_then(|d| d.type_string.as_deref())
            .unwrap_or("")
    }

    /// What a memory allocation allocates, or `None` when this creates a contract:
    /// `new T[](n)`, `new bytes(n)` and `new string(n)` create no contract.
    fn allocated(&self) -> Option<&str> {
        let tn = &self.type_name;
        let alloc = tn.node_type == "ArrayTypeName"
            || (tn.node_type == "ElementaryTypeName"
                && matches!(tn.name.as_deref(), Some("bytes" | "string")));
        let t = self.type_string();
        let t = t.strip_suffix(" pointer").unwrap_or(t);
        alloc.then_some(if t.is_empty() { "a dynamic type" } else { t })
    }

    /// The contract this creates: the type string's contract, else the type name as written.
    fn created(&self) -> &str {
        let tn = &self.type_name;
        let ty = self.type_string();
        if let Some(name) = ty.strip_prefix("contract ") {
            return name;
        }
        tn.path_node
            .as_ref()
            .and_then(|p| p.name.as_deref())
            .filter(|x| !x.is_empty())
            .or(tn.name.as_deref().filter(|x| !x.is_empty()))
            .unwrap_or(if ty.is_empty() { "an unknown type" } else { ty })
    }
}

/// The ids of the `NewExpression` nodes among `all` that carry a salt option: the expression
/// of a `FunctionCallOptions` whose names include `salt`, which solc compiles to CREATE2.
fn salted_news(all: &[&Value]) -> FxHashSet<i64> {
    all.iter()
        .filter(|n| nt(n) == "FunctionCallOptions")
        .filter_map(|n| <FunctionCallOptions as serde::Deserialize>::deserialize(*n).ok())
        .filter(|o| {
            o.names.iter().any(|x| x == "salt") && o.expression.node_type == "NewExpression"
        })
        .map(|o| o.expression.id)
        .collect()
}

/// Why the Lean frontend cannot flatten `cdef` over its linearization `lin`, the order solc gives
/// as far as the closure holds it: a base the closure does not declare (`C: a base outside the
/// source unit`), else a contract of the order whose name another contract of the closure shares.
/// Every contract definition is decoded once ([`ContractDefinition`]); one that does not decode
/// is a base outside what the closure declares.
fn linearization_why(cx: &Cx<'_>, cdef: &Value, lin: &[&Value]) -> Option<String> {
    let outside = |name: &str| Some(format!("{name}: a base outside the source unit"));
    let Some(target) = ContractDefinition::decode(cdef) else { return outside("the contract") };
    let defs: FxHashMap<i64, ContractDefinition> = cx
        .by_id
        .values()
        .filter_map(|n| ContractDefinition::decode(n))
        .map(|d| (d.id, d))
        .collect();
    if target.linearized_base_contracts.iter().any(|id| !defs.contains_key(id)) {
        return outside(&target.name);
    }
    let order: Vec<&ContractDefinition> = lin
        .iter()
        .filter_map(|c| ContractDefinition::decode(c))
        .filter_map(|c| defs.get(&c.id))
        .collect();
    if order.len() != lin.len() {
        return outside(&target.name);
    }
    for c in &order {
        if c.base_contracts.iter().any(|b| !defs.contains_key(&b.base_name.referenced_declaration))
        {
            return outside(&c.name);
        }
    }
    let mut count: FxHashMap<&str, usize> = FxHashMap::default();
    for d in defs.values() {
        *count.entry(d.name.as_str()).or_default() += 1;
    }
    let mut shared: Vec<&str> =
        order.iter().map(|c| c.name.as_str()).filter(|name| count[name] > 1).collect();
    shared.sort_unstable();
    shared.first().map(|name| {
        format!("two contracts share the name {name}, and the Lean frontend finds bases by name")
    })
}

/// What the linearization check reads of a `ContractDefinition` of the solc AST JSON, decoded
/// once. The AST is an open schema (solc adds fields), so unknown fields are ignored, but every
/// field read here is required: a node of another type, or one missing any of them, does not
/// decode, and so counts as a base outside the closure.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContractDefinition {
    node_type: ContractDefinitionTag,
    id: i64,
    name: String,
    linearized_base_contracts: Vec<i64>,
    base_contracts: Vec<InheritanceSpecifier>,
}

/// The `nodeType` `ContractDefinition`, and only it.
#[derive(serde::Deserialize)]
enum ContractDefinitionTag {
    ContractDefinition,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct InheritanceSpecifier {
    base_name: BaseName,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BaseName {
    referenced_declaration: i64,
}

impl ContractDefinition {
    fn decode(n: &Value) -> Option<Self> {
        let d: Self = serde::Deserialize::deserialize(n).ok()?;
        let ContractDefinitionTag::ContractDefinition = d.node_type;
        Some(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ContractDefinition decodes only with every field the linearization check reads; a
    /// missing one is not read as empty.
    #[test]
    fn contract_definition_requires_its_fields() {
        let full = serde_json::json!({
            "nodeType": "ContractDefinition", "id": 7, "name": "C",
            "linearizedBaseContracts": [7, 3],
            "baseContracts": [{ "baseName": { "referencedDeclaration": 3 } }],
        });
        let d = ContractDefinition::decode(&full).unwrap();
        assert_eq!((d.id, d.linearized_base_contracts.as_slice()), (7, &[7, 3][..]));
        for missing in ["linearizedBaseContracts", "baseContracts", "name", "id"] {
            let mut v = full.clone();
            v.as_object_mut().unwrap().remove(missing);
            assert!(ContractDefinition::decode(&v).is_none(), "{missing}");
        }
        let mut v = full.clone();
        v["baseContracts"][0]["baseName"].as_object_mut().unwrap().remove("referencedDeclaration");
        assert!(ContractDefinition::decode(&v).is_none());
        let mut v = full;
        v["nodeType"] = "FunctionDefinition".into();
        assert!(ContractDefinition::decode(&v).is_none());
    }
}
