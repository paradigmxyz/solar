//! The frontend differential: solar's own front end (its solc-compatible AST, built from its HIR:
//! types, resolved declarations, linearizations) against solc's AST, on the fields
//! solidity-lean's importer (scripts/solc_ast_to_lean_source.py) reads, and the importer's Lean
//! output from each. A mismatch is a place where the source SolidCore certifies against (solc's
//! reading) and the source solar compiled (solar's reading) can differ.
//!
//! Every document is decoded once into serde types. The AST is a typed tree ([AstNode],
//! [AstValue]): each node's `nodeType` and the references compared by declaration (ids,
//! linearizations, overload and base links, selectors) are typed fields; the remaining fields
//! stay in the tree so that the importer's own field lists, which are data read from the
//! importer, select what is compared without this file restating them.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The importer's field classes, as (node type, dotted field path) pairs.
pub struct Fields {
    pub child: BTreeSet<(String, String)>,
    pub scalar: BTreeSet<(String, String)>,
}

/// What the importer prints of its field classes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldsDoc {
    child: Vec<(String, String)>,
    scalar: Vec<(String, String)>,
}

pub fn fields(lean_dir: &Path) -> Result<Fields, String> {
    let code = "import sys, json\nsys.path.insert(0, sys.argv[1])\nimport solc_ast_to_lean_source as m\nprint(json.dumps({'child': sorted(m.SOURCE_CHILD_FIELDS), 'scalar': sorted(m.SOURCE_SCALAR_FIELDS | m.ANALYSIS_SCALAR_FIELDS)}))";
    let out = Command::new("python3")
        .args(["-I", "-B", "-c", code])
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .arg(lean_dir.join("scripts"))
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "reading the importer's fields: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let doc: FieldsDoc =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("the importer's fields: {e}"))?;
    Ok(Fields { child: doc.child.into_iter().collect(), scalar: doc.scalar.into_iter().collect() })
}

/// One AST node: its type, the references compared by what they resolve to, and its other
/// fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AstNode {
    pub node_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referenced_declaration: Option<i64>,
    /// A user-defined operator's function declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linearized_base_contracts: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_functions: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overloaded_declarations: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_selector: Option<String>,
    #[serde(flatten)]
    pub rest: BTreeMap<String, AstValue>,
}

/// A field's value in the AST tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AstValue {
    Node(Box<AstNode>),
    List(Vec<AstValue>),
    Map(BTreeMap<String, AstValue>),
    Str(String),
    Int(i64),
    Bool(bool),
    Null,
}

impl AstNode {
    fn str_field(&self, k: &str) -> Option<&str> {
        match self.rest.get(k) {
            Some(AstValue::Str(s)) => Some(s),
            _ => None,
        }
    }
    pub fn id(&self) -> Option<i64> {
        match self.rest.get("id") {
            Some(AstValue::Int(i)) => Some(*i),
            _ => None,
        }
    }
    pub fn name(&self) -> Option<&str> {
        self.str_field("name")
    }
    fn src_start(&self) -> &str {
        self.str_field("src").and_then(|s| s.split(':').next()).unwrap_or("")
    }
    /// The value at a dotted path the importer names (such as typeDescriptions.typeString).
    pub fn at(&self, path: &str) -> Option<&AstValue> {
        let mut segs = path.split('.');
        let mut cur = self.rest.get(segs.next()?)?;
        for seg in segs {
            cur = match cur {
                AstValue::Map(m) => m.get(seg)?,
                AstValue::Node(n) => n.rest.get(seg)?,
                _ => return None,
            };
        }
        Some(cur)
    }
    /// Mutable access to a dotted path, for the controls.
    #[cfg(test)]
    pub fn at_mut(&mut self, path: &str) -> Option<&mut AstValue> {
        let mut segs = path.split('.');
        let mut cur = self.rest.get_mut(segs.next()?)?;
        for seg in segs {
            cur = match cur {
                AstValue::Map(m) => m.get_mut(seg)?,
                AstValue::Node(n) => n.rest.get_mut(seg)?,
                _ => return None,
            };
        }
        Some(cur)
    }
    /// Every node below this one, this one first.
    pub fn visit<'a>(&'a self, f: &mut impl FnMut(&'a AstNode)) {
        f(self);
        for v in self.rest.values() {
            v.visit(f);
        }
    }
    #[cfg(test)]
    pub fn visit_mut(&mut self, f: &mut impl FnMut(&mut AstNode) -> bool) -> bool {
        if f(self) {
            return true;
        }
        self.rest.values_mut().any(|v| v.visit_mut(f))
    }
}

impl AstValue {
    fn visit<'a>(&'a self, f: &mut impl FnMut(&'a AstNode)) {
        match self {
            AstValue::Node(n) => n.visit(f),
            AstValue::List(l) => l.iter().for_each(|v| v.visit(f)),
            AstValue::Map(m) => m.values().for_each(|v| v.visit(f)),
            _ => {}
        }
    }
    #[cfg(test)]
    fn visit_mut(&mut self, f: &mut impl FnMut(&mut AstNode) -> bool) -> bool {
        match self {
            AstValue::Node(n) => n.visit_mut(f),
            AstValue::List(l) => l.iter_mut().any(|v| v.visit_mut(f)),
            AstValue::Map(m) => m.values_mut().any(|v| v.visit_mut(f)),
            _ => false,
        }
    }
    fn is_nodes(&self) -> bool {
        match self {
            AstValue::Node(_) => true,
            AstValue::List(l) => l.iter().any(|x| matches!(x, AstValue::Node(_))),
            _ => false,
        }
    }
    fn render(&self) -> String {
        let s = serde_json::to_string(self).unwrap_or_default();
        if s.len() > 160 { format!("{}…", &s[..160]) } else { s }
    }
}

/// A source's AST and the units it imports (for resolving references into them).
pub struct Unit {
    pub main: AstNode,
    pub imported: Vec<AstNode>,
}

/// The importer's standard-JSON request.
#[derive(Serialize)]
struct Request<'a> {
    language: &'static str,
    sources: BTreeMap<&'a str, RequestSource>,
    settings: Settings,
}

#[derive(Serialize)]
struct RequestSource {
    content: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    output_selection: BTreeMap<&'static str, BTreeMap<&'static str, Vec<&'static str>>>,
}

/// A compiler's standard-JSON output: an open schema (compilers add fields), so unknown fields
/// are allowed here; the parts read are typed.
#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    errors: Vec<Diagnostic>,
    #[serde(default)]
    sources: BTreeMap<String, SourceOutput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Diagnostic {
    severity: String,
    message: String,
    formatted_message: Option<String>,
}

#[derive(Deserialize)]
struct SourceOutput {
    ast: AstNode,
}

/// The AST a compiler's standard JSON gives for `sol`, with the importer's request.
pub fn ast(compiler: &Path, sol: &Path) -> Result<Unit, String> {
    let name = sol.to_string_lossy().into_owned();
    let content = std::fs::read_to_string(sol).map_err(|e| e.to_string())?;
    let req = Request {
        language: "Solidity",
        sources: BTreeMap::from([(name.as_str(), RequestSource { content })]),
        settings: Settings {
            output_selection: BTreeMap::from([("*", BTreeMap::from([("", vec!["ast"])]))]),
        },
    };
    let mut child = Command::new(compiler)
        .arg("--standard-json")
        .current_dir(sol.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("running {}: {e}", compiler.display()))?;
    let body = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    child.stdin.take().unwrap().write_all(&body).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let mut parsed: Output = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("{} gave no readable JSON: {e}", compiler.display()))?;
    let errors: Vec<String> = parsed
        .errors
        .iter()
        .filter(|e| e.severity == "error")
        .map(|e| e.formatted_message.clone().unwrap_or_else(|| e.message.clone()))
        .collect();
    if !errors.is_empty() {
        return Err(format!("{} refuses: {}", compiler.display(), errors.join(" | ")));
    }
    let main = parsed.sources.remove(&name).ok_or("no AST")?.ast;
    Ok(Unit { main, imported: parsed.sources.into_values().map(|s| s.ast).collect() })
}

/// A type identifier with the AST ids it embeds (`t_struct$_S_$12_storage`) left out.
fn norm_ids(v: Option<&AstValue>) -> Option<AstValue> {
    match v {
        Some(AstValue::Str(s)) => {
            let mut out = String::with_capacity(s.len());
            let b = s.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'_'
                    && i + 1 < b.len()
                    && b[i + 1] == b'$'
                    && i + 2 < b.len()
                    && b[i + 2].is_ascii_digit()
                {
                    out.push_str("_$");
                    i += 2;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    continue;
                }
                out.push(b[i] as char);
                i += 1;
            }
            Some(AstValue::Str(out))
        }
        other => other.cloned(),
    }
}

/// Every node by id, to compare what a reference resolves to rather than its number.
fn index(u: &Unit) -> HashMap<i64, String> {
    let mut out = HashMap::new();
    let mut add = |n: &AstNode| {
        if let Some(id) = n.id() {
            out.insert(id, format!("{} {}@{}", n.node_type, n.name().unwrap_or(""), n.src_start()));
        }
    };
    u.main.visit(&mut add);
    for i in &u.imported {
        i.visit(&mut add);
    }
    out
}

/// Every mismatch between two ASTs on the importer's fields. Imported units are compared by the
/// references into them.
pub fn compare(fields: &Fields, a: &Unit, b: &Unit) -> Vec<Mismatch> {
    let mut w = Walk { f: fields, ids_a: index(a), ids_b: index(b), out: vec![] };
    w.node("", &a.main, &b.main);
    w.out
}

pub struct Mismatch {
    pub path: String,
    pub node: String,
    pub field: String,
    pub solc: String,
    pub solar: String,
}

struct Walk<'a> {
    f: &'a Fields,
    ids_a: HashMap<i64, String>,
    ids_b: HashMap<i64, String>,
    out: Vec<Mismatch>,
}

fn short(v: Option<&AstValue>) -> String {
    v.map(AstValue::render).unwrap_or_else(|| "(absent)".into())
}

fn resolve(ids: &HashMap<i64, String>, id: i64) -> String {
    ids.get(&id).cloned().unwrap_or_else(|| format!("#{id}"))
}

fn resolve_one(ids: &HashMap<i64, String>, v: Option<i64>) -> String {
    v.map(|i| resolve(ids, i)).unwrap_or_else(|| "(absent)".into())
}

fn resolve_list(ids: &HashMap<i64, String>, v: &Option<Vec<i64>>) -> String {
    match v {
        None => "(absent)".into(),
        Some(l) => {
            format!("[{}]", l.iter().map(|i| resolve(ids, *i)).collect::<Vec<_>>().join(", "))
        }
    }
}

impl Walk<'_> {
    fn push(
        &mut self,
        path: &str,
        node: &str,
        field: impl Into<String>,
        solc: String,
        solar: String,
    ) {
        self.out.push(Mismatch {
            path: path.into(),
            node: node.into(),
            field: field.into(),
            solc,
            solar,
        });
    }

    fn node(&mut self, path: &str, a: &AstNode, b: &AstNode) {
        let ta = a.node_type.as_str();
        if ta != b.node_type {
            self.push(path, ta, "nodeType", ta.into(), b.node_type.clone());
            return;
        }
        let here = format!("{path}/{ta}{}", a.name().map(|n| format!("({n})")).unwrap_or_default());
        let scalars: Vec<String> =
            self.f.scalar.iter().filter(|(t, _)| t == ta).map(|(_, f)| f.clone()).collect();
        for field in scalars {
            // Lists of nodes are walked as children; a user-defined operator's `function` is a
            // declaration, compared below by what it resolves to.
            if field == "function" {
                continue;
            }
            let (va, vb) = (a.at(&field), b.at(&field));
            if va.is_some_and(AstValue::is_nodes) || vb.is_some_and(AstValue::is_nodes) {
                continue;
            }
            // Ids inside type identifiers are numbers each compiler picks: left out.
            if norm_ids(va) != norm_ids(vb) {
                self.push(&here, ta, field, short(va), short(vb));
            }
        }
        // What names resolve to, and the C3 linearization, compared by declaration.
        let refs = [
            (
                "referencedDeclaration",
                resolve_one(&self.ids_a, a.referenced_declaration),
                resolve_one(&self.ids_b, b.referenced_declaration),
            ),
            (
                "function",
                resolve_one(&self.ids_a, a.function),
                resolve_one(&self.ids_b, b.function),
            ),
            (
                "linearizedBaseContracts",
                resolve_list(&self.ids_a, &a.linearized_base_contracts),
                resolve_list(&self.ids_b, &b.linearized_base_contracts),
            ),
            (
                "baseFunctions",
                resolve_list(&self.ids_a, &a.base_functions),
                resolve_list(&self.ids_b, &b.base_functions),
            ),
            (
                "overloadedDeclarations",
                resolve_list(&self.ids_a, &a.overloaded_declarations),
                resolve_list(&self.ids_b, &b.overloaded_declarations),
            ),
        ];
        for (field, ra, rb) in refs {
            if ra != rb {
                self.push(&here, ta, field, ra, rb);
            }
        }
        if let (Some(sa), Some(sb)) = (&a.function_selector, &b.function_selector)
            && sa != sb
        {
            self.push(&here, ta, "functionSelector", sa.clone(), sb.clone());
        }
        let children: Vec<String> =
            self.f.child.iter().filter(|(t, _)| t == ta).map(|(_, f)| f.clone()).collect();
        for field in children {
            match (a.at(&field), b.at(&field)) {
                (None | Some(AstValue::Null), None | Some(AstValue::Null)) => {}
                (Some(AstValue::List(xa)), Some(AstValue::List(xb))) => {
                    let xa: Vec<&AstValue> = xa.iter().filter(|x| **x != AstValue::Null).collect();
                    let xb: Vec<&AstValue> = xb.iter().filter(|x| **x != AstValue::Null).collect();
                    if xa.len() != xb.len() {
                        self.push(
                            &here,
                            ta,
                            format!("{field}.len"),
                            xa.len().to_string(),
                            xb.len().to_string(),
                        );
                    }
                    for (i, (x, y)) in xa.iter().zip(xb.iter()).enumerate() {
                        let at = format!("{here}.{field}[{i}]");
                        match (x, y) {
                            (AstValue::Node(x), AstValue::Node(y)) => self.node(&at, x, y),
                            (x, y) if x == y => {}
                            (x, y) => self.push(&at, ta, field.clone(), x.render(), y.render()),
                        }
                    }
                }
                (Some(AstValue::Node(x)), Some(AstValue::Node(y))) => {
                    self.node(&format!("{here}.{field}"), x, y)
                }
                (x, y) if x == y => {}
                (x, y) => self.push(&here, ta, field, short(x), short(y)),
            }
        }
    }
}

/// The importer's Lean module of `contract` from `compiler`'s AST, and the same text without the
/// source-name line (what is compared: each compiler names the source its own way).
fn lean_text(
    lean_dir: &Path,
    compiler: &Path,
    sol: &Path,
    contract: &str,
) -> Result<(String, String), String> {
    let out = Command::new("python3")
        .args(["-I", "-B"])
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .arg(lean_dir.join("scripts/solc_ast_to_lean_source.py"))
        .arg(sol)
        .args(["--contract", contract, "--namespace", "DiffHarness.Src", "--body-only", "--solc"])
        .arg(compiler)
        .env("CONTEST_DISABLE_CACHE", "1")
        .current_dir(sol.parent().unwrap_or(Path::new(".")))
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .trim()
            .lines()
            .last()
            .unwrap_or("")
            .to_string());
    }
    let body = crate::lean::importer_body(&String::from_utf8_lossy(&out.stdout), contract)?;
    let compared = body
        .lines()
        .filter(|l| !l.starts_with("def importedSourceName"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok((body, compared))
}

/// One mismatch as the report shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub path: String,
    pub field: String,
    pub solc: String,
    pub solar: String,
}

/// Each compiler's refusal, when one refuses the source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acceptance {
    pub solc: Option<String>,
    pub solar: Option<String>,
}

/// The importer's Lean text from each AST.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImporterDiff {
    pub same: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solc_refusal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solar_refusal: Option<String>,
    /// When both front ends gave the same module: whether SolidCore's type checker accepts it,
    /// once Lean elaborated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_accepted: Option<bool>,
    /// Why Lean does not elaborate that module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_error: Option<String>,
}

/// Both front ends' modules elaborated: their verdicts must agree.
pub(crate) fn module_agreement(
    solc: Result<bool, String>,
    solar: Result<bool, String>,
) -> Result<bool, String> {
    match (solc, solar) {
        (Ok(a), Ok(b)) if a == b => Ok(a),
        (Ok(a), Ok(b)) => Err(format!("SolidCore accepts solc's module: {a}, solar's: {b}")),
        (Err(e), _) => Err(format!("solc's module: {e}")),
        (_, Err(e)) => Err(format!("solar's module: {e}")),
    }
}

/// How the frontend check runs Lean.
pub struct LeanCfg<'a> {
    pub lake: &'a Path,
    pub work: PathBuf,
    pub mem_mb: u64,
    pub timeout: std::time::Duration,
}

/// The frontend report of one source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendReport {
    pub source: PathBuf,
    pub contract: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ast_mismatches: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ast_classes: Option<BTreeMap<String, usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ast_examples: Option<Vec<Example>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<Acceptance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub importer: Option<ImporterDiff>,
    /// What the report concludes ([verdict]).
    pub verdict: crate::report::Verdict,
}

/// What one source's frontend report concludes: agree only when both compilers accept it, their
/// ASTs match on every importer field and the importer prints the same Lean from each.
/// A difference between the two front ends (a mismatch, different Lean text, or only one compiler
/// or importer accepting the source) diverges; both refusing is incomplete coverage.
pub fn verdict(r: &FrontendReport) -> crate::report::Verdict {
    use crate::report::Verdict;
    if r.error.is_some() {
        return Verdict::Error;
    }
    if let Some(a) = &r.acceptance {
        return if a.solc.is_some() != a.solar.is_some() {
            Verdict::Diverge
        } else {
            Verdict::Incomplete
        };
    }
    if r.ast_mismatches.is_none_or(|n| n > 0) {
        return if r.ast_mismatches.is_some() { Verdict::Diverge } else { Verdict::Incomplete };
    }
    match &r.importer {
        None => Verdict::Incomplete,
        // The same module from both: it agrees only once Lean elaborated it.
        Some(i) if i.same && i.solc_refusal.is_none() && i.solar_refusal.is_none() => {
            if i.module_accepted.is_some() && i.module_error.is_none() {
                Verdict::Agree
            } else {
                Verdict::Incomplete
            }
        }
        Some(i) if i.solc_refusal.is_some() && i.solar_refusal.is_some() => Verdict::Incomplete,
        Some(_) => Verdict::Diverge,
    }
}

pub fn check(
    lean_dir: &Path,
    solc: &Path,
    solar: &Path,
    sol: &Path,
    contract: &str,
    cfg: &LeanCfg<'_>,
) -> FrontendReport {
    let mut report = FrontendReport {
        source: sol.to_path_buf(),
        contract: contract.to_string(),
        error: None,
        ast_mismatches: None,
        ast_classes: None,
        ast_examples: None,
        acceptance: None,
        importer: None,
        verdict: crate::report::Verdict::Error,
    };
    let sol = match sol.canonicalize() {
        Ok(p) => p,
        Err(e) => {
            report.error = Some(e.to_string());
            return report;
        }
    };
    report.source = sol.clone();
    let fields = match fields(lean_dir) {
        Ok(f) => f,
        Err(e) => {
            report.error = Some(e);
            return report;
        }
    };
    let (a, b) = (ast(solc, &sol), ast(solar, &sol));
    match (&a, &b) {
        (Ok(a), Ok(b)) => {
            let out = compare(&fields, a, b);
            let mut by_class: BTreeMap<String, usize> = BTreeMap::new();
            for m in &out {
                *by_class.entry(format!("{}.{}", m.node, m.field)).or_default() += 1;
            }
            report.ast_mismatches = Some(out.len());
            report.ast_classes = Some(by_class);
            report.ast_examples = Some(
                out.iter()
                    .take(40)
                    .map(|m| Example {
                        path: m.path.clone(),
                        field: m.field.clone(),
                        solc: m.solc.clone(),
                        solar: m.solar.clone(),
                    })
                    .collect(),
            );
        }
        _ => {
            report.acceptance = Some(Acceptance {
                solc: a.as_ref().err().cloned(),
                solar: b.as_ref().err().cloned(),
            })
        }
    }
    let (la, lb) =
        (lean_text(lean_dir, solc, &sol, contract), lean_text(lean_dir, solar, &sol, contract));
    let none = ImporterDiff {
        same: false,
        first_line: None,
        solc: None,
        solar: None,
        solc_refusal: None,
        solar_refusal: None,
        module_accepted: None,
        module_error: None,
    };
    report.importer = Some(match (&la, &lb) {
        // The same module from both: Lean elaborates each compiler's original (source-name line
        // included), and both must give the same verdict.
        (Ok((full_a, x)), Ok((full_b, y))) if x == y => {
            let run = |name: &str, full: &str| {
                crate::lean::elaborate_module(
                    lean_dir,
                    cfg.lake,
                    &cfg.work.join(name),
                    full,
                    cfg.mem_mb,
                    cfg.timeout,
                )
            };
            match module_agreement(run("solc", full_a), run("solar", full_b)) {
                Ok(accepted) => {
                    ImporterDiff { same: true, module_accepted: Some(accepted), ..none }
                }
                Err(e) => ImporterDiff { same: true, module_error: Some(e), ..none },
            }
        }
        (Ok((_, x)), Ok((_, y))) => {
            let xs: Vec<&str> = x.lines().collect();
            let ys: Vec<&str> = y.lines().collect();
            let first = xs
                .iter()
                .zip(ys.iter())
                .position(|(p, q)| p != q)
                .unwrap_or(xs.len().min(ys.len()));
            ImporterDiff {
                first_line: Some(first + 1),
                solc: xs.get(first).map(|s| s.chars().take(300).collect()),
                solar: ys.get(first).map(|s| s.chars().take(300).collect()),
                ..none
            }
        }
        _ => ImporterDiff {
            same: la.is_err() && lb.is_err(),
            solc_refusal: la.err(),
            solar_refusal: lb.err(),
            ..none
        },
    });
    report.verdict = verdict(&report);
    report
}
