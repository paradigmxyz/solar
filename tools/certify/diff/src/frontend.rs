//! The frontend differential: solar's own front end (its solc-compatible AST, built from its HIR:
//! types, resolved declarations, linearizations) against solc's AST, on the fields
//! solidity-lean's importer (scripts/solc_ast_to_lean_source.py) reads, and the importer's Lean
//! output from each. A mismatch is a place where the source SolidCore certifies against (solc's
//! reading) and the source solar compiled (solar's reading) can differ.

use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

/// The importer's field classes, read from the importer itself.
pub struct Fields {
    pub child: BTreeSet<(String, String)>,
    pub scalar: BTreeSet<(String, String)>,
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
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let set = |k: &str| -> BTreeSet<(String, String)> {
        v[k].as_array()
            .unwrap()
            .iter()
            .map(|p| (p[0].as_str().unwrap().to_string(), p[1].as_str().unwrap().to_string()))
            .collect()
    };
    Ok(Fields { child: set("child"), scalar: set("scalar") })
}

/// The AST a compiler's standard JSON gives for `sol`, with the importer's request.
pub fn ast(compiler: &Path, sol: &Path) -> Result<Value, String> {
    let name = sol.to_string_lossy().into_owned();
    let content = std::fs::read_to_string(sol).map_err(|e| e.to_string())?;
    let req = json!({
        "language": "Solidity",
        "sources": { name.clone(): { "content": content } },
        "settings": { "outputSelection": { "*": { "": ["ast"] } } },
    });
    let mut child = Command::new(compiler)
        .arg("--standard-json")
        .current_dir(sol.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("running {}: {e}", compiler.display()))?;
    child.stdin.take().unwrap().write_all(req.to_string().as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("{} gave no JSON: {e}", compiler.display()))?;
    let errors: Vec<String> = v["errors"]
        .as_array()
        .map(|es| {
            es.iter()
                .filter(|e| e["severity"] == "error")
                .map(|e| {
                    e["formattedMessage"]
                        .as_str()
                        .or(e["message"].as_str())
                        .unwrap_or("?")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    if !errors.is_empty() {
        return Err(format!("{} refuses: {}", compiler.display(), errors.join(" | ")));
    }
    // The source's AST, with every source unit it imports under "imported" for resolving names.
    let mut main = v["sources"][&name]["ast"].clone();
    if !main.is_object() {
        return Err("no AST".into());
    }
    let others: Vec<Value> = v["sources"]
        .as_object()
        .map(|m| m.iter().filter(|(k, _)| *k != &name).map(|(_, s)| s["ast"].clone()).collect())
        .unwrap_or_default();
    main["__imported"] = Value::Array(others);
    Ok(main)
}

fn is_nodes(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Object(m)) => m.contains_key("nodeType"),
        Some(Value::Array(a)) => a.iter().any(|x| x.get("nodeType").is_some()),
        _ => false,
    }
}

/// A type identifier with the AST ids it embeds (`t_struct$_S_$12_storage`) left out.
fn norm_ids(v: Option<&Value>) -> Option<Value> {
    match v {
        Some(Value::String(s)) => {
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
            Some(Value::String(out))
        }
        other => other.cloned(),
    }
}

fn get_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for seg in path.split('.') {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

/// Every node by id, to compare what a reference resolves to rather than its number.
fn index(v: &Value, out: &mut HashMap<i64, String>) {
    match v {
        Value::Object(m) => {
            if let (Some(id), Some(t)) =
                (m.get("id").and_then(|i| i.as_i64()), m.get("nodeType").and_then(|t| t.as_str()))
            {
                let name = m.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let start = m
                    .get("src")
                    .and_then(|s| s.as_str())
                    .and_then(|s| s.split(':').next())
                    .unwrap_or("");
                out.insert(id, format!("{t} {name}@{start}"));
            }
            for (_, c) in m {
                index(c, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|c| index(c, out)),
        _ => {}
    }
}

/// Every mismatch between two ASTs on the importer's fields. Imported units are compared by the
/// references into them.
pub fn compare(fields: &Fields, a: &Value, b: &Value) -> Vec<Mismatch> {
    let mut w = Walk { f: fields, ids_a: HashMap::new(), ids_b: HashMap::new(), out: vec![] };
    index(a, &mut w.ids_a);
    index(b, &mut w.ids_b);
    w.node("", a, b);
    w.out
}

struct Compared {
    out: Vec<Mismatch>,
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

fn short(v: Option<&Value>) -> String {
    match v {
        None => "(absent)".into(),
        Some(v) => {
            let s = v.to_string();
            if s.len() > 160 { format!("{}…", &s[..160]) } else { s }
        }
    }
}

impl Walk<'_> {
    fn resolved(&self, ids: &HashMap<i64, String>, v: Option<&Value>) -> String {
        match v {
            Some(Value::Number(n)) => {
                n.as_i64().and_then(|i| ids.get(&i).cloned()).unwrap_or_else(|| format!("#{n}"))
            }
            Some(Value::Array(a)) => format!(
                "[{}]",
                a.iter().map(|x| self.resolved(ids, Some(x))).collect::<Vec<_>>().join(", ")
            ),
            other => short(other),
        }
    }

    fn node(&mut self, path: &str, a: &Value, b: &Value) {
        let ta = a["nodeType"].as_str().unwrap_or("");
        let tb = b["nodeType"].as_str().unwrap_or("");
        if ta != tb {
            self.out.push(Mismatch {
                path: path.into(),
                node: ta.into(),
                field: "nodeType".into(),
                solc: ta.into(),
                solar: tb.into(),
            });
            return;
        }
        let here = format!(
            "{path}/{ta}{}",
            a["name"].as_str().map(|n| format!("({n})")).unwrap_or_default()
        );
        let scalars: Vec<String> =
            self.f.scalar.iter().filter(|(t, _)| t == ta).map(|(_, f)| f.clone()).collect();
        for field in scalars {
            let (va, vb) = (get_path(a, &field), get_path(b, &field));
            // Lists of nodes are walked as children; ids inside type identifiers are numbers each
            // compiler picks, so they are compared by the declaration's name.
            // A user-defined operator's `function` is a declaration id, compared below by what
            // it resolves to.
            if is_nodes(va) || is_nodes(vb) || field == "function" {
                continue;
            }
            let (na, nb) = (norm_ids(va), norm_ids(vb));
            if na != nb {
                self.out.push(Mismatch {
                    path: here.clone(),
                    node: ta.into(),
                    field,
                    solc: short(va),
                    solar: short(vb),
                });
            }
        }
        // What names resolve to, and the C3 linearization, compared by declaration.
        for field in [
            "referencedDeclaration",
            "function",
            "linearizedBaseContracts",
            "baseFunctions",
            "overloadedDeclarations",
        ] {
            let (va, vb) = (a.get(field), b.get(field));
            if va.is_none() && vb.is_none() {
                continue;
            }
            let (ra, rb) = (self.resolved(&self.ids_a, va), self.resolved(&self.ids_b, vb));
            if ra != rb {
                self.out.push(Mismatch {
                    path: here.clone(),
                    node: ta.into(),
                    field: field.into(),
                    solc: ra,
                    solar: rb,
                });
            }
        }
        if let (Some(sa), Some(sb)) = (a.get("functionSelector"), b.get("functionSelector")) {
            if sa != sb {
                self.out.push(Mismatch {
                    path: here.clone(),
                    node: ta.into(),
                    field: "functionSelector".into(),
                    solc: short(Some(sa)),
                    solar: short(Some(sb)),
                });
            }
        }
        let children: Vec<String> =
            self.f.child.iter().filter(|(t, _)| t == ta).map(|(_, f)| f.clone()).collect();
        for field in children {
            let (ca, cb) = (get_path(a, &field), get_path(b, &field));
            match (ca, cb) {
                (None | Some(Value::Null), None | Some(Value::Null)) => {}
                (Some(Value::Array(xa)), Some(Value::Array(xb))) => {
                    let xa: Vec<&Value> = xa.iter().filter(|x| !x.is_null()).collect();
                    let xb: Vec<&Value> = xb.iter().filter(|x| !x.is_null()).collect();
                    if xa.len() != xb.len() {
                        self.out.push(Mismatch {
                            path: here.clone(),
                            node: ta.into(),
                            field: format!("{field}.len"),
                            solc: xa.len().to_string(),
                            solar: xb.len().to_string(),
                        });
                    }
                    for (i, (x, y)) in xa.iter().zip(xb.iter()).enumerate() {
                        self.node(&format!("{here}.{field}[{i}]"), x, y);
                    }
                }
                (Some(x @ Value::Object(_)), Some(y @ Value::Object(_))) => {
                    self.node(&format!("{here}.{field}"), x, y)
                }
                (x, y) => self.out.push(Mismatch {
                    path: here.clone(),
                    node: ta.into(),
                    field,
                    solc: short(x),
                    solar: short(y),
                }),
            }
        }
    }
}

/// The importer's Lean text of `contract` from `compiler`'s AST.
fn lean_text(
    lean_dir: &Path,
    compiler: &Path,
    sol: &Path,
    contract: &str,
) -> Result<String, String> {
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
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with("def importedSourceName"))
        .collect::<Vec<_>>()
        .join("\n"))
}

pub fn check(lean_dir: &Path, solc: &Path, solar: &Path, sol: &Path, contract: &str) -> Value {
    let sol = match sol.canonicalize() {
        Ok(p) => p,
        Err(e) => return json!({ "error": e.to_string() }),
    };
    let fields = match fields(lean_dir) {
        Ok(f) => f,
        Err(e) => return json!({ "error": e }),
    };
    let (a, b) = (ast(solc, &sol), ast(solar, &sol));
    let mut report = json!({ "source": sol, "contract": contract });
    match (&a, &b) {
        (Ok(a), Ok(b)) => {
            let w = Compared { out: compare(&fields, a, b) };
            let mut by_class: BTreeMap<String, usize> = BTreeMap::new();
            for m in &w.out {
                *by_class.entry(format!("{}.{}", m.node, m.field)).or_default() += 1;
            }
            report["ast_mismatches"] = json!(w.out.len());
            report["ast_classes"] = json!(by_class);
            report["ast_examples"] = json!(
                w.out
                    .iter()
                    .take(40)
                    .map(|m| json!({
                        "path": m.path, "field": m.field, "solc": m.solc, "solar": m.solar
                    }))
                    .collect::<Vec<_>>()
            );
        }
        _ => {
            report["acceptance"] = json!({ "solc": a.as_ref().err(), "solar": b.as_ref().err() });
        }
    }
    let (la, lb) =
        (lean_text(lean_dir, solc, &sol, contract), lean_text(lean_dir, solar, &sol, contract));
    report["importer"] = match (&la, &lb) {
        (Ok(x), Ok(y)) if x == y => json!({ "same": true }),
        (Ok(x), Ok(y)) => {
            let xs: Vec<&str> = x.lines().collect();
            let ys: Vec<&str> = y.lines().collect();
            let first = xs
                .iter()
                .zip(ys.iter())
                .position(|(p, q)| p != q)
                .unwrap_or(xs.len().min(ys.len()));
            json!({ "same": false, "first_line": first + 1,
                    "solc": xs.get(first).map(|s| s.chars().take(300).collect::<String>()),
                    "solar": ys.get(first).map(|s| s.chars().take(300).collect::<String>()) })
        }
        _ => {
            json!({ "same": la.is_ok() == lb.is_ok() && la.is_err(), "solc_refusal": la.err(), "solar_refusal": lb.err() })
        }
    };
    report
}
