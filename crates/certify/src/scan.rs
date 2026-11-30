//! Checks on Lean text the driver reads or hands to Lean: that an export is whole
//! ([`check_vc_export`], [`check_spec_export`]), the namespace of a run's exported stages
//! ([`of_run`], [`of_gen`]), the scan of Lean code for constructs the kernel does not check
//! ([`scan_code`], [`audit_scan`]), and the Keccak-256 of selectors and topics ([`selector`]).

use crate::{Error, Result, util};
use solar_certify_schema::{Body, manifest::StageManifest};
use std::{
    fmt,
    path::{Path, PathBuf},
};

// ---------------------------------------------------------------------------------------------
// Keccak-256.
// ---------------------------------------------------------------------------------------------

/// Keccak-256 (the pre-NIST padding Ethereum uses) of `data`.
///
/// The driver uses it only to write untrusted data: each selector and topic it writes is checked
/// again by the kernel against its own Keccak-256, so an error here fails the run and cannot
/// change what is stated.
pub fn keccak256(data: &[u8]) -> [u8; 32] {
    alloy_primitives::keccak256(data).0
}

/// The 4-byte selector of a signature such as `transfer(address,uint256)`, as a number.
pub fn selector(signature: &str) -> u32 {
    let h = keccak256(signature.as_bytes());
    u32::from_be_bytes([h[0], h[1], h[2], h[3]])
}

/// The selector of a signature as 8 lowercase hex digits.
pub fn selector_hex(signature: &str) -> String {
    format!("{:08x}", selector(signature))
}

/// The event topic of a signature as 64 lowercase hex digits.
pub fn topic_hex(signature: &str) -> String {
    util::keccak256_hex(signature.as_bytes())
}

// ---------------------------------------------------------------------------------------------
// Export namespaces.
// ---------------------------------------------------------------------------------------------

/// The default prefix of the stages' namespace (solar's `-Zlean-stages-namespace`).
///
/// solar puts a contract's stage definitions under the prefix, then the contract's name, and
/// records the namespace in the export's manifest. The driver exports each run under its own
/// namespace, `SolarTV.Export.<run name>`, so a published statement whose imports reach another
/// export of a contract with the same name still elaborates. An export without a recorded
/// namespace is under the default one.
pub const DEFAULT_NAMESPACE: &str = "SolarTV.Export";

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_rest(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Whether `s` is a plain Lean identifier component: `[A-Za-z_][A-Za-z0-9_]*`.
pub fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(is_ident_start) && chars.all(is_ident_rest)
}

/// The contract's name as the exporter writes it in a namespace: as it is when it is a plain
/// identifier starting with a letter, else in `«»`.
pub fn contract_ident(contract: &str) -> String {
    let mut chars = contract.chars();
    let plain = chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(is_ident_rest);
    if plain { contract.to_string() } else { format!("«{contract}»") }
}

/// The namespace of `contract`'s definitions under `prefix`.
pub fn of_contract(contract: &str, prefix: &str) -> String {
    format!("{prefix}.{}", contract_ident(contract))
}

/// The prefix the driver exports run `name` under (passed as `-Zlean-stages-namespace`).
/// Refused unless `name` is a Lean identifier.
pub fn run_prefix(name: &str) -> Result<String> {
    if !is_ident(name) {
        return Err(Error::refused(format!("run name {} is not a Lean identifier", py_repr(name))));
    }
    Ok(format!("{DEFAULT_NAMESPACE}.{name}"))
}

/// The namespace of `contract`'s definitions in run `name`'s export.
pub fn of_run(name: &str, contract: &str) -> Result<String> {
    Ok(of_contract(contract, &run_prefix(name)?))
}

/// The namespace of an export directory: the one its `manifest.json` records (a
/// `stage_manifest` document, or a plain object with `contract` and `namespace`), else (an
/// export without a manifest, such as a test's copy of some stages) the namespace its
/// `Bytecode.lean` or first stage file opens.
pub fn of_gen(dir: &Path) -> Result<String> {
    let manifest = dir.join("manifest.json");
    if manifest.exists() {
        let text = util::read_to_string(&manifest)?;
        let bad = |e: &dyn fmt::Display| Error::Other(format!("{}: {e}", manifest.display()));
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| bad(&e))?;
        let (namespace, contract) = if value.get("schema").is_some() {
            let m = StageManifest::read(&text).map_err(|e| bad(&e))?;
            (Some(m.namespace), m.contract)
        } else {
            let namespace = value.get("namespace").and_then(|v| v.as_str()).map(str::to_string);
            let contract = value
                .get("contract")
                .and_then(|v| v.as_str())
                .ok_or_else(|| bad(&"no contract"))?
                .to_string();
            (namespace, contract)
        };
        return Ok(match namespace {
            Some(ns) if !ns.is_empty() => ns,
            _ => of_contract(&contract, DEFAULT_NAMESPACE),
        });
    }
    let mut files = vec![dir.join("Bytecode.lean")];
    let mut stages: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "lean"))
            .collect(),
        Err(_) => Vec::new(),
    };
    stages.sort();
    files.extend(stages);
    for f in files {
        if !f.is_file() {
            continue;
        }
        let text = util::read_to_string(&f)?;
        if let Some(ns) = opened_namespace(&text) {
            return Ok(ns.to_string());
        }
    }
    Err(Error::Other(format!(
        "{}: no manifest.json and no stage file with a namespace",
        dir.display()
    )))
}

/// The first `namespace X` line of `text` (a whole line, `X` without whitespace).
fn opened_namespace(text: &str) -> Option<&str> {
    text.split('\n').find_map(|l| {
        let ns = l.strip_prefix("namespace ")?;
        (!ns.is_empty() && !ns.chars().any(char::is_whitespace)).then_some(ns)
    })
}

/// The namespace a `shape.json` names (`export_ns`), or the default one for `contract`.
pub fn of_shape(shape: &serde_json::Value, contract: &str) -> String {
    match shape.get("export_ns").and_then(|v| v.as_str()) {
        Some(ns) if !ns.is_empty() => ns.to_string(),
        _ => of_contract(contract, DEFAULT_NAMESPACE),
    }
}

// ---------------------------------------------------------------------------------------------
// Whole exports.
// ---------------------------------------------------------------------------------------------

/// What a spec export must be about.
#[derive(Clone, Debug, Default)]
pub struct SpecExpect<'a> {
    /// The source whose SHA-256 the manifest must record.
    pub source: Option<&'a Path>,
    /// The contract whose `Bundle` the export must define.
    pub contract: Option<&'a str>,
    /// The bytecode SHA-256 the manifest must record (any case).
    pub bytecode_sha256: Option<&'a str>,
}

/// The lines of an export once it is known to be non-empty UTF-8 ending with a newline and
/// closing `ns` exactly once, as its last line, after opening it exactly once.
fn whole_lines(kind: &str, path: &Path, ns: &str) -> Result<Vec<String>> {
    let p = path.display();
    let data = util::read(path).map_err(|e| match e {
        Error::Io { source, .. } => {
            Error::refused(format!("the {kind} export is missing: {}", py_os_error(&source, path)))
        }
        e => e,
    })?;
    if data.trim_ascii().is_empty() {
        return Err(Error::refused(format!("the {kind} export {p} is empty")));
    }
    let text = String::from_utf8(data).map_err(|e| {
        Error::refused(format!(
            "the {kind} export {p} is not UTF-8 (cut inside a character?): {}",
            py_utf8_error(e.as_bytes(), e.utf8_error())
        ))
    })?;
    let Some(body) = text.strip_suffix('\n') else {
        return Err(Error::refused(format!(
            "the {kind} export {p} does not end with a newline: it is truncated"
        )));
    };
    let lines: Vec<String> = body.split('\n').map(str::to_string).collect();
    let last = lines.iter().rev().find(|l| !l.trim().is_empty()).map_or("", String::as_str);
    let end = format!("end {ns}");
    if last != end {
        return Err(Error::refused(format!(
            "the {kind} export {p} does not end with 'end {ns}' (its last line is {}): it is truncated",
            py_repr(&prefix(last, 80))
        )));
    }
    let open = format!("namespace {ns}");
    let opens = lines.iter().filter(|l| **l == open).count();
    if opens != 1 {
        return Err(Error::refused(format!(
            "the {kind} export {p} opens namespace {ns} {opens} times, not once"
        )));
    }
    let ends = lines.iter().filter(|l| **l == end).count();
    if ends != 1 {
        return Err(Error::refused(format!(
            "the {kind} export {p} closes namespace {ns} {ends} times, not once"
        )));
    }
    Ok(lines)
}

fn whole(path: &Path, lines: &[String], ns: &str) -> String {
    format!("export: {} is whole ({} lines, ends with end {ns})", path.display(), lines.len())
}

/// Checks that solar-verify's `--dump-lean` verification conditions at `path` are whole: the
/// generator's comment, `import Verify.VC.Term`, `namespace NS` once, the script and transcript
/// definitions, and `end NS` as the last line, ended by a newline. A truncated file lacks the end
/// line or the definitions after the cut, and is refused with what is missing. Returns the line
/// the driver prints.
pub fn check_vc_export(path: &Path, ns: &str) -> Result<String> {
    let lines = whole_lines("vc", path, ns)?;
    let p = path.display();
    if !lines[0].starts_with("-- Generated by solar-verify --dump-lean") {
        return Err(Error::refused(format!(
            "the vc export {p} does not start with solar-verify's comment"
        )));
    }
    for need in
        ["import Verify.VC.Term", "def script : List Cmd := [", "def transcript : String := "]
    {
        if !lines.iter().any(|l| l.starts_with(need)) {
            return Err(Error::refused(format!("the vc export {p} has no '{}'", need.trim())));
        }
    }
    Ok(whole(path, &lines, ns))
}

/// Checks that `--emit-lean-spec`'s specification at `path` is whole: `import
/// Verify.Spec.Contract` first, `namespace MODULE` once, its one manifest with the source's
/// SHA-256 (and, when expected, the bytecode's), the contract's `Bundle`, the trusted list, and
/// `end MODULE` as the last line, ended by a newline. The digests are read from the manifest's
/// own definition only, each exactly once. Returns the line the driver prints.
pub fn check_spec_export(path: &Path, module: &str, expect: &SpecExpect<'_>) -> Result<String> {
    let lines = whole_lines("spec", path, module)?;
    let p = path.display();
    if lines[0] != "import Verify.Spec.Contract" {
        return Err(Error::refused(format!(
            "the spec export {p} does not start with import Verify.Spec.Contract"
        )));
    }
    for need in ["def manifest : Manifest :=", "def trusted : List String :="] {
        let n = lines.iter().filter(|l| l.starts_with(need)).count();
        if n != 1 {
            return Err(Error::refused(format!("the spec export {p} has {n} '{need}', not one")));
        }
    }
    let manifest = manifest_fields(&lines);
    let bundles: Vec<&str> = lines.iter().filter_map(|l| bundle_name(l)).collect();
    if bundles.is_empty() {
        return Err(Error::refused(format!("the spec export {p} defines no Bundle")));
    }
    if let Some(c) = expect.contract.filter(|c| !c.is_empty())
        && !bundles.contains(&c)
    {
        return Err(Error::refused(format!(
            "the spec export {p} has no Bundle {c} (it has {})",
            bundles.join(", ")
        )));
    }
    let Some(src) = expect.source.filter(|s| !s.as_os_str().is_empty()) else {
        return Err(Error::refused("the spec export check needs --source"));
    };
    let sha = util::sha256_hex(&util::read(src)?);
    let got = digest(&manifest, "sourceSha256", path)?;
    if got != sha {
        return Err(Error::refused(format!(
            "the spec export {p} is of a source with SHA-256 {got}, not {} ({sha})",
            src.display()
        )));
    }
    if let Some(want) = expect.bytecode_sha256 {
        let want = want.to_lowercase();
        if !is_sha256(&want) {
            return Err(Error::refused(format!(
                "--bytecode-sha256 {} is not a SHA-256",
                py_repr(&prefix(&want, 80))
            )));
        }
        let got = digest(&manifest, "bytecodeSha256", path)?;
        if got != want {
            return Err(Error::refused(format!(
                "the spec export {p} is about bytecode with SHA-256 {got}, not the run's ({want})"
            )));
        }
    }
    Ok(whole(path, &lines, module))
}

/// `X` of a line `def X : Bundle where`, `X` without whitespace.
fn bundle_name(line: &str) -> Option<&str> {
    let name = line.strip_prefix("def ")?.strip_suffix(" : Bundle where")?;
    (!name.is_empty() && !name.chars().any(char::is_whitespace)).then_some(name)
}

/// The `k := "v"` fields of the manifest's definition: the lines after `def manifest :
/// Manifest :=` up to the first blank line or the next definition. Each field's values, in order.
fn manifest_fields(lines: &[String]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let Some(i) = lines.iter().position(|l| l.starts_with("def manifest : Manifest :=")) else {
        return out;
    };
    for l in &lines[i + 1..] {
        let stop = ["def", "theorem", "abbrev", "end", "namespace", "/-"];
        if l.trim().is_empty() || stop.iter().any(|s| l.starts_with(s)) {
            break;
        }
        for (k, v) in quoted_fields(l) {
            match out.iter_mut().find(|(key, _)| *key == k) {
                Some((_, vs)) => vs.push(v),
                None => out.push((k, vec![v])),
            }
        }
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Every non-overlapping `WORD := "VALUE"` of a line, left to right, `VALUE` without a quote or
/// a backslash.
fn quoted_fields(line: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_word(chars[i]) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && is_word(chars[j]) {
            j += 1;
        }
        let sep = [' ', ':', '=', ' ', '"'];
        if chars.len() >= j + sep.len() && chars[j..j + sep.len()] == sep {
            let start = j + sep.len();
            let mut k = start;
            while k < chars.len() && chars[k] != '"' && chars[k] != '\\' {
                k += 1;
            }
            if k < chars.len() && chars[k] == '"' {
                out.push((chars[i..j].iter().collect(), chars[start..k].iter().collect()));
                i = k + 1;
                continue;
            }
        }
        i = j;
    }
    out
}

fn digest(manifest: &[(String, Vec<String>)], field: &str, path: &Path) -> Result<String> {
    let vs = manifest.iter().find(|(k, _)| k == field).map_or(&[][..], |(_, vs)| vs.as_slice());
    if vs.len() != 1 {
        return Err(Error::refused(format!(
            "the spec export {}'s manifest records {field} {} times, not once",
            path.display(),
            vs.len()
        )));
    }
    if !is_sha256(&vs[0]) {
        return Err(Error::refused(format!(
            "the spec export {}'s manifest {field} {} is not a SHA-256",
            path.display(),
            py_repr(&prefix(&vs[0], 80))
        )));
    }
    Ok(vs[0].clone())
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// ---------------------------------------------------------------------------------------------
// Code scan.
// ---------------------------------------------------------------------------------------------

/// The text with comments blanked, line by line: nested block comments become spaces (their
/// newlines kept), line comments are dropped. String literals are kept as code, so they can only
/// add hits.
pub fn code_lines(text: &str) -> Vec<String> {
    let t: Vec<char> = text.chars().collect();
    let n = t.len();
    let at = |i: usize, s: [char; 2]| i + 1 < n && t[i] == s[0] && t[i + 1] == s[1];
    let mut out = String::with_capacity(text.len());
    let (mut depth, mut i, mut in_str) = (0usize, 0usize, false);
    while i < n {
        let c = t[i];
        if depth == 0 && in_str {
            out.push(c);
            if c == '\\' && i + 1 < n {
                out.push(t[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
        } else if at(i, ['/', '-']) {
            depth += 1;
            i += 2;
        } else if depth > 0 && at(i, ['-', '/']) {
            depth -= 1;
            i += 2;
        } else if depth > 0 {
            out.push(if c == '\n' { '\n' } else { ' ' });
            i += 1;
        } else if at(i, ['-', '-']) {
            i = t[i..].iter().position(|&c| c == '\n').map_or(n, |j| i + j);
        } else {
            if c == '"' {
                in_str = true;
            }
            out.push(c);
            i += 1;
        }
    }
    out.split('\n').map(str::to_string).collect()
}

/// Whether a line of code uses a construct the kernel does not check: `sorry`, `native_decide`,
/// `bv_decide`, `ofReduceBool`/`ofReduceNat`, `implemented_by`, `@[extern`, `unsafe`, an
/// `axiom` declaration or `debug.skipKernelTC`.
pub fn is_banned(line: &str) -> bool {
    const ANYWHERE: [&str; 7] = [
        "native_decide",
        "bv_decide",
        "ofReduceBool",
        "ofReduceNat",
        "implemented_by",
        "@[extern",
        "debug.skipKernelTC",
    ];
    ANYWHERE.iter().any(|s| line.contains(s))
        || has_word(line, "sorry")
        || has_word(line, "unsafe")
        || declares_axiom(line)
}

/// Whether `word` occurs in `line` between word boundaries.
fn has_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(i, _)| {
        let before = line[..i].chars().next_back();
        let after = line[i + word.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// `^\s*((private|protected|noncomputable)\s+)*axiom\b`.
fn declares_axiom(line: &str) -> bool {
    let mut rest = line.trim_start();
    loop {
        if let Some(r) = rest.strip_prefix("axiom")
            && !r.chars().next().is_some_and(is_word)
        {
            return true;
        }
        let Some(r) = ["private", "protected", "noncomputable"]
            .iter()
            .find_map(|m| rest.strip_prefix(m))
            .filter(|r| r.starts_with(char::is_whitespace))
        else {
            return false;
        };
        rest = r.trim_start();
    }
}

/// A line of code a scan matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanHit {
    /// The file.
    pub file: PathBuf,
    /// The 1-based line.
    pub line: usize,
    /// The line's code, trimmed.
    pub text: String,
}

impl fmt::Display for ScanHit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file.display(), self.line, self.text)
    }
}

/// Every line of the `.lean` files under `roots` (a `.lean` file itself, or every `.lean` file
/// below a directory, sorted) whose code, outside comments, `banned` matches. Comments are
/// skipped so that prose naming a construct is not mistaken for its use. A root that does not
/// exist is refused with exit status 2, as a scan failure.
pub fn scan_code(roots: &[PathBuf], banned: &dyn Fn(&str) -> bool) -> Result<Vec<ScanHit>> {
    let mut hits = Vec::new();
    for root in roots {
        if !root.exists() {
            return Err(Error::Refused {
                message: format!("scan: no such path: {}", root.display()),
                exit: 2,
            });
        }
        let files = if root.is_file() {
            vec![root.clone()]
        } else {
            let mut files = Vec::new();
            lean_files(root, &mut files)?;
            files.sort();
            files
        };
        for f in files {
            if f.extension().is_none_or(|x| x != "lean") {
                continue;
            }
            let bytes = util::read(&f)?;
            let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n");
            for (k, line) in code_lines(&text).iter().enumerate() {
                if banned(line) {
                    hits.push(ScanHit {
                        file: f.clone(),
                        line: k + 1,
                        text: line.trim().to_string(),
                    });
                }
            }
        }
    }
    Ok(hits)
}

/// The `.lean` files below `dir`, without following directory links.
fn lean_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
        let path = entry.path();
        let ty =
            entry.file_type().map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
        if ty.is_dir() {
            lean_files(&path, out)?;
        } else if path.extension().is_some_and(|x| x == "lean") && path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// The audit's code scan: refused, listing the lines, when a `.lean` file under `roots` uses a
/// construct the kernel does not check ([`is_banned`]).
pub fn audit_scan(roots: &[PathBuf]) -> Result<()> {
    if roots.is_empty() {
        return Err(Error::refused("usage: audit scan PATH..."));
    }
    let hits = scan_code(roots, &is_banned)
        .map_err(|e| Error::refused(format!("the scan of the Lean files failed: {e}")))?;
    if hits.is_empty() {
        return Ok(());
    }
    let mut message: String = hits.iter().map(|h| format!("{h}\n")).collect();
    message.push_str("Lean files use a construct the kernel does not check (above)");
    Err(Error::refused(message))
}

// ---------------------------------------------------------------------------------------------
// Messages.
// ---------------------------------------------------------------------------------------------

/// The first `n` characters of `s`.
fn prefix(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A string quoted as Python's `repr` quotes it, the way the driver's messages always have.
pub(crate) fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// An I/O error as Python's `OSError` prints it: `[Errno 2] No such file or directory: 'PATH'`.
fn py_os_error(e: &std::io::Error, path: &Path) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    match e.raw_os_error() {
        Some(code) => format!("[Errno {code}] {text}: {}", py_repr(&path.display().to_string())),
        None => text.to_string(),
    }
}

/// A UTF-8 error as Python's decoder words it.
fn py_utf8_error(bytes: &[u8], e: std::str::Utf8Error) -> String {
    let pos = e.valid_up_to();
    let byte = bytes.get(pos).copied().unwrap_or(0);
    let reason = match e.error_len() {
        None => "unexpected end of data",
        Some(_) if matches!(byte, 0x80..=0xc1 | 0xf5..=0xff) => "invalid start byte",
        Some(_) => "invalid continuation byte",
    };
    format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {pos}: {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scan")
    }

    fn refusal<T: fmt::Debug>(r: Result<T>) -> String {
        match r {
            Err(e) => e.to_string(),
            Ok(v) => panic!("not refused: {v:?}"),
        }
    }

    #[test]
    fn keccak() {
        assert_eq!(
            alloy_primitives::hex::encode(keccak256(b"")),
            "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
        );
        assert_eq!(selector_hex("transfer(address,uint256)"), "a9059cbb");
        assert_eq!(selector("transfer(address,uint256)"), 0xa9059cbb);
        assert_eq!(
            topic_hex("Transfer(address,address,uint256)"),
            "ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"
        );
    }

    #[test]
    fn run_namespace() {
        assert_eq!(of_run("c4_31c39cd4", "Main").unwrap(), "SolarTV.Export.c4_31c39cd4.Main");
        assert_eq!(of_contract("A$b", DEFAULT_NAMESPACE), "SolarTV.Export.«A$b»");
        assert_eq!(of_contract("_x", DEFAULT_NAMESPACE), "SolarTV.Export.«_x»");
        assert_data_eq!(refusal(run_prefix("1x")), str!["run name '1x' is not a Lean identifier"]);
        assert!(run_prefix("_r1").is_ok());
    }

    #[test]
    fn manifest_records_it() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        std::fs::write(dir.join("manifest.json"), r#"{"contract": "C", "namespace": "R.x.C"}"#)
            .unwrap();
        assert_eq!(of_gen(dir).unwrap(), "R.x.C");
        std::fs::write(dir.join("manifest.json"), r#"{"contract": "C"}"#).unwrap();
        assert_eq!(of_gen(dir).unwrap(), "SolarTV.Export.C");
        std::fs::write(dir.join("manifest.json"), r#"{"contract": "C", "namespace": ""}"#).unwrap();
        assert_eq!(of_gen(dir).unwrap(), "SolarTV.Export.C");
    }

    #[test]
    fn stage_files_without_a_manifest() {
        assert_eq!(of_gen(&fixtures().join("gen")).unwrap(), "SolarTV.Export.r_1.C");
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("A.lean"), "-- x\nnamespace  bad x\nnamespace X.Y\n").unwrap();
        assert_eq!(of_gen(t.path()).unwrap(), "X.Y");
        let empty = tempfile::tempdir().unwrap();
        assert!(
            of_gen(empty.path())
                .unwrap_err()
                .to_string()
                .ends_with(": no manifest.json and no stage file with a namespace")
        );
    }

    #[test]
    fn shape_names_it() {
        assert_eq!(of_shape(&serde_json::json!({"export_ns": "A.B.C"}), "C"), "A.B.C");
        assert_eq!(of_shape(&serde_json::json!({}), "C"), "SolarTV.Export.C");
    }

    fn vc(text: &str) -> String {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("VC.lean");
        std::fs::write(&p, text).unwrap();
        let out = match check_vc_export(&p, "Certified.M.VC") {
            Ok(s) => s,
            Err(e) => e.to_string(),
        };
        out.replace(&p.display().to_string(), "VC.lean")
    }

    #[test]
    fn vc_export() {
        let good = util::read_to_string(&fixtures().join("export/VC.lean")).unwrap();
        assert_data_eq!(
            vc(&good),
            str!["export: VC.lean is whole (7 lines, ends with end Certified.M.VC)"]
        );
        assert_data_eq!(vc(""), str!["the vc export VC.lean is empty"]);
        assert_data_eq!(
            vc(good.trim_end()),
            str!["the vc export VC.lean does not end with a newline: it is truncated"]
        );
        let cut = &good[..good.find("def transcript").unwrap()];
        assert_data_eq!(
            vc(cut),
            str![
                "the vc export VC.lean does not end with 'end Certified.M.VC' (its last line is 'def script : List Cmd := [ ]'): it is truncated"
            ]
        );
        assert_data_eq!(
            vc(&good.replace("def transcript", "def other")),
            str!["the vc export VC.lean has no 'def transcript : String :='"]
        );
        assert_data_eq!(
            vc(&good.replace("import Verify.VC.Term\n", "namespace Certified.M.VC\n")),
            str!["the vc export VC.lean opens namespace Certified.M.VC 2 times, not once"]
        );
        assert_data_eq!(
            vc(&good.replace("-- Generated", "-- Written")),
            str!["the vc export VC.lean does not start with solar-verify's comment"]
        );
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("VC.lean");
        std::fs::write(&p, b"-- \xe2\x82\n").unwrap();
        assert!(refusal(check_vc_export(&p, "N")).ends_with(
            "is not UTF-8 (cut inside a character?): 'utf-8' codec can't decode byte 0xe2 in position 3: invalid continuation byte"
        ));
        assert_data_eq!(
            refusal(check_vc_export(Path::new("/nonexistent/VC.lean"), "N")),
            str![
                "the vc export is missing: [Errno 2] No such file or directory: '/nonexistent/VC.lean'"
            ]
        );
    }

    fn spec(text: &str, expect: &SpecExpect<'_>) -> String {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("Spec.lean");
        std::fs::write(&p, text).unwrap();
        let out = match check_spec_export(&p, "Certified.M.Spec", expect) {
            Ok(s) => s,
            Err(e) => e.to_string(),
        };
        out.replace(&p.display().to_string(), "Spec.lean")
    }

    #[test]
    fn spec_export() {
        let dir = fixtures().join("export");
        let source = dir.join("Main.sol");
        let sha = util::sha256_hex(&util::read(&source).unwrap());
        let bc = "ab".repeat(32);
        let good = util::read_to_string(&dir.join("Spec.lean.in"))
            .unwrap()
            .replace("@SOURCE@", &sha)
            .replace("@BYTECODE@", &bc);
        let upper = bc.to_uppercase();
        let all = SpecExpect {
            source: Some(&source),
            contract: Some("Main"),
            bytecode_sha256: Some(&upper),
        };
        assert_data_eq!(
            spec(&good, &all),
            str!["export: Spec.lean is whole (16 lines, ends with end Certified.M.Spec)"]
        );
        assert_data_eq!(
            spec(&good, &SpecExpect { contract: Some("Other"), ..all.clone() }),
            str!["the spec export Spec.lean has no Bundle Other (it has Main, Helper)"]
        );
        assert_data_eq!(
            spec(&good, &SpecExpect { source: None, ..all.clone() }),
            str!["the spec export check needs --source"]
        );
        assert_data_eq!(
            spec(&good.replace(&sha, &"0".repeat(64)), &all),
            str![
                "the spec export Spec.lean is of a source with SHA-256 0000000000000000000000000000000000000000000000000000000000000000, not [..]Main.sol ([..])"
            ]
        );
        assert_data_eq!(
            spec(&good, &SpecExpect { bytecode_sha256: Some("xyz"), ..all.clone() }),
            str!["--bytecode-sha256 'xyz' is not a SHA-256"]
        );
        let other = "cd".repeat(32);
        assert_data_eq!(
            spec(&good, &SpecExpect { bytecode_sha256: Some(&other), ..all.clone() }),
            str![
                "the spec export Spec.lean is about bytecode with SHA-256 abababababababababababababababababababababababababababababababab, not the run's (cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd)"
            ]
        );
        // A digest outside the manifest's definition does not count.
        let moved = good.replacen(&format!("  sourceSha256 := \"{sha}\"\n"), "", 1).replace(
            "def trusted",
            &format!("def x := {{ sourceSha256 := \"{sha}\" }}\ndef trusted"),
        );
        assert_data_eq!(
            spec(&moved, &all),
            str!["the spec export Spec.lean's manifest records sourceSha256 0 times, not once"]
        );
        let twice = good
            .replace("  bytecodeSha256", &format!("  sourceSha256 := \"{sha}\"\n  bytecodeSha256"));
        assert_data_eq!(
            spec(&twice, &all),
            str!["the spec export Spec.lean's manifest records sourceSha256 2 times, not once"]
        );
        assert_data_eq!(
            spec(&good.replace(&sha, "nothex"), &all),
            str!["the spec export Spec.lean's manifest sourceSha256 'nothex' is not a SHA-256"]
        );
        assert_data_eq!(
            spec(&good.replace(" : Bundle where", " : Bundle"), &all),
            str!["the spec export Spec.lean defines no Bundle"]
        );
        assert_data_eq!(
            spec(&good.replace("def trusted", "def untrusted"), &all),
            str!["the spec export Spec.lean has 0 'def trusted : List String :=', not one"]
        );
        assert_data_eq!(
            spec(&good.replacen("import Verify.Spec.Contract\n", "\n", 1), &all),
            str!["the spec export Spec.lean does not start with import Verify.Spec.Contract"]
        );
    }

    #[test]
    fn fields() {
        assert_eq!(
            quoted_fields(r#"{ a := "x", b_1 := "y\z", c := "", d:="no" }"#),
            [("a".to_string(), "x".to_string()), ("c".to_string(), String::new())]
        );
    }

    #[test]
    fn comments_are_not_code() {
        let text = "a -- sorry\n/- sorry /- nested -/ still\n-/ b \"-- s\\\"orry\" /-x-/c\n";
        assert_eq!(code_lines(text), ["a ", "                     ", " b \"-- s\\\"orry\"  c", ""]);
    }

    #[test]
    fn banned() {
        for l in [
            "  sorry",
            "by native_decide",
            "@[extern \"f\"] def f",
            "private noncomputable axiom foo : False",
            "axiom x",
            "unsafe def f",
            "set_option debug.skipKernelTC true",
            "exact (ofReduceBool _ _ h)",
        ] {
            assert!(is_banned(l), "{l}");
        }
        for l in ["sorryAx", "theorem axiomatic", "x.unsafeCast", "private def axiom2", "  axioms"]
        {
            assert!(!is_banned(l), "{l}");
        }
    }

    #[test]
    fn scan() {
        let root = fixtures().join("lean");
        let hits = scan_code(std::slice::from_ref(&root), &is_banned).unwrap();
        let listing: String = hits
            .iter()
            .map(|h| format!("{}\n", h.to_string().replace(&format!("{}/", root.display()), "")))
            .collect();
        assert_data_eq!(
            listing,
            str![[r#"
A.lean:3:theorem t : 1 = 1 := by sorry
sub/B.lean:2:axiom bad : False
sub/B.lean:4:def s := "sorry"

"#]]
        );
        assert!(scan_code(&[root.join("Clean.lean")], &is_banned).unwrap().is_empty());
        assert!(scan_code(&[root.join("notes.txt")], &is_banned).unwrap().is_empty());
        let e = scan_code(&[root.join("missing")], &is_banned).unwrap_err();
        assert_eq!(e.exit(), 2);
        assert!(audit_scan(&[root.join("Clean.lean")]).is_ok());
        let e = refusal(audit_scan(&[root.join("A.lean")]));
        assert!(e.ends_with(
            "A.lean:3:theorem t : 1 = 1 := by sorry\nLean files use a construct the kernel does not check (above)"
        ));
    }
}
