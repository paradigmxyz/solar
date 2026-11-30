//! The language version a source is written for: every source of the compilation must be one the
//! compiler gives the semantics it is written for.
//!
//! The compiler implements Solidity 0.8 and only warns about a version pragma it does not match,
//! so a source written for an older version (`pragma solidity ^0.6.0`) compiles with 0.8's
//! checked arithmetic and ABI coder v2, and a `pragma abicoder v1` source compiles with ABI coder
//! v2. Neither has the semantics of the version it is written for, so both are outside the
//! certified subset: a version pragma none of 0.8.0 to the compiler's own 0.8 release matches,
//! a version pragma that cannot be read, and `pragma abicoder v1`.

use super::{Cx, arr, int, nodes, nt};
use serde_json::Value;
use solar_config::version::solc_semver_version;
use solar_sema::{
    ast::{SemverOp, SemverReqComponentKind, SemverVersion, SemverVersionNumber},
    interface::Span,
};

/// Every pragma of the compilation outside the certified subset, in source order, with why.
///
/// The version pragmas bind together: one release the compiler implements must meet every one of
/// them, as one compiler compiles every source. Each pragma no such release meets is named; when
/// each is met by some release but none meets them all, the first is named with the others.
pub(super) fn blocks<'a>(cx: &Cx<'a>) -> Vec<(&'a Value, String)> {
    let mut units: Vec<&Value> =
        cx.by_id.values().copied().filter(|n| nt(n) == "SourceUnit").collect();
    units.sort_by_key(|n| int(n, "id"));
    let mut out = Vec::new();
    let mut versions = Vec::new();
    for n in units.into_iter().flat_map(nodes).filter(|n| nt(n) == "PragmaDirective") {
        let tokens: Vec<&str> = arr(n, "literals").iter().filter_map(Value::as_str).collect();
        let text = cx.text(n).trim_end_matches(';').trim_end();
        match tokens.as_slice() {
            ["solidity", req @ ..] => match requirement(req) {
                None => out.push((n, format!("the version pragma `{text}` cannot be read"))),
                Some(dis) if !semantics().any(|v| admits(&dis, &v)) => out.push((
                    n,
                    format!(
                        "`{text}` excludes 0.8: the compiler gives the source 0.8's semantics (checked arithmetic, ABI coder v2), not those of the version it is written for"
                    ),
                )),
                Some(dis) => versions.push((n, text, dis)),
            },
            ["abicoder", "v1"] => out.push((
                n,
                "`pragma abicoder v1`: the compiler decodes and encodes with ABI coder v2, not the ABI coder v1 the source asks for".into(),
            )),
            _ => {}
        }
    }
    if out.is_empty()
        && let Some(&(first, text, _)) = versions.first()
        && !semantics().any(|v| versions.iter().all(|(_, _, dis)| admits(dis, &v)))
    {
        let others: Vec<String> = versions[1..].iter().map(|(_, t, _)| format!("`{t}`")).collect();
        out.push((
            first,
            format!(
                "`{text}` and {} admit no common 0.8 release: no one compiler version compiles every source of the compilation",
                others.join(", ")
            ),
        ));
    }
    out
}

/// Whether some conjunction of the requirement meets the version.
fn admits(dis: &[Vec<SemverReqComponentKind>], version: &SemverVersion) -> bool {
    dis.iter().any(|con| con.iter().all(|c| c.matches(version)))
}

/// The versions whose semantics the compiler implements: 0.8.0 to its own 0.8 release.
fn semantics() -> impl Iterator<Item = SemverVersion> {
    let own = solc_semver_version();
    let last = if (own.major, own.minor) == (0, 8) { own.patch } else { 0 };
    (0..=last).map(|patch| semver::Version::new(0, 8, patch).into())
}

/// A version requirement from the tokens of its pragma, as its AST JSON `literals` hold them (a
/// version is split into tokens, `0.4` and `.18`): its `||`-separated conjunctions of
/// comparators, or none when a token is not one of a requirement.
fn requirement(tokens: &[&str]) -> Option<Vec<Vec<SemverReqComponentKind>>> {
    let mut dis = Vec::new();
    for con in tokens.split(|&t| t == "||") {
        let mut cs = Vec::new();
        let mut i = 0;
        while i < con.len() {
            let op = match con[i] {
                "^" => Some(SemverOp::Caret),
                "~" => Some(SemverOp::Tilde),
                ">=" => Some(SemverOp::GreaterEq),
                "<=" => Some(SemverOp::LessEq),
                ">" => Some(SemverOp::Greater),
                "<" => Some(SemverOp::Less),
                "=" => Some(SemverOp::Exact),
                _ => None,
            };
            i += usize::from(op.is_some());
            let left = version(con, &mut i)?;
            if op.is_none() && con.get(i) == Some(&"-") {
                i += 1;
                let right = version(con, &mut i)?;
                cs.push(SemverReqComponentKind::Range(left, right));
            } else {
                cs.push(SemverReqComponentKind::Op(op, left));
            }
        }
        if cs.is_empty() {
            return None;
        }
        dis.push(cs);
    }
    (!dis.is_empty()).then_some(dis)
}

/// The version that starts at token `*i`: its first token and every token that continues it (one
/// that starts with `.`, or any after a token that ends with one), at most three numbers or
/// wildcards (`*`, `x`, `X`).
fn version(tokens: &[&str], i: &mut usize) -> Option<SemverVersion> {
    let mut text = String::from(*tokens.get(*i)?);
    *i += 1;
    while let Some(t) = tokens.get(*i)
        && (t.starts_with('.') || text.ends_with('.'))
    {
        text.push_str(t);
        *i += 1;
    }
    let mut parts = text.split('.').map(|p| match p {
        "*" | "x" | "X" => Some(SemverVersionNumber::Wildcard),
        _ if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            p.parse().ok().map(SemverVersionNumber::Number)
        }
        _ => None,
    });
    let major = parts.next()??;
    let (minor, patch) = match (parts.next(), parts.next(), parts.next()) {
        (None, None, None) => (None, None),
        (Some(minor), None, None) => (Some(minor?), None),
        (Some(minor), Some(patch), None) => (Some(minor?), Some(patch?)),
        _ => return None,
    };
    Some(SemverVersion { span: Span::DUMMY, major, minor, patch })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether some 0.8 release the compiler implements meets the requirement of the tokens.
    fn admits_0_8(tokens: &[&str]) -> Option<bool> {
        let dis = requirement(tokens)?;
        Some(semantics().any(|v| admits(&dis, &v)))
    }

    /// Whether one release the compiler implements meets every requirement.
    fn common(reqs: &[&[&str]]) -> bool {
        let dis: Vec<_> = reqs.iter().map(|r| requirement(r).unwrap()).collect();
        semantics().any(|v| dis.iter().all(|d| admits(d, &v)))
    }

    #[test]
    fn one_version_for_the_compilation() {
        assert!(common(&[&["^", "0.8", ".0"], &["0.8", ".19"]]));
        assert!(common(&[&[">=", "0.8", ".10"], &["<", "0.8", ".20"]]));
        // Each meets some 0.8 release, but no release meets both.
        assert!(!common(&[&["<", "0.8", ".10"], &[">=", "0.8", ".20"]]));
        assert!(!common(&[&["0.8", ".19"], &["0.8", ".26"]]));
    }

    #[test]
    fn admits_some_0_8() {
        for tokens in [
            &["^", "0.8", ".20"][..],
            &["0.8", ".19"],
            &["=", "0.8", ".0"],
            &[">=", "0.6", ".0"],
            &[">=", "0.5", ".0", "<", "0.9", ".0"],
            &["^", "0.8", ".0", "||", "0.6", ".", "x"],
            &["0.8", ".", "x"],
            &["0.8", ".", "*"],
            &["*"],
            &["0.8", ".20", "-", "0.8", ".30"],
            &["0.6", ".0", "-", "0.8", ".0"],
        ] {
            assert_eq!(admits_0_8(tokens), Some(true), "{tokens:?}");
        }
    }

    #[test]
    fn excludes_0_8() {
        for tokens in [
            &["0.6", ".12"][..],
            &["^", "0.4", ".18"],
            &["~", "0.7", ".6"],
            &[">=", "0.4", ".22", "<", "0.6"],
            &["<", "0.8", ".0"],
            &["^", "0.9", ".0"],
            &["0.6", ".", "x", "||", "0.7"],
            &["0.5", ".0", "-", "0.7", ".6"],
        ] {
            assert_eq!(admits_0_8(tokens), Some(false), "{tokens:?}");
        }
        // Past the compiler's own release: its semantics are not known to be the compiler's.
        let own = solc_semver_version();
        let next = format!(".{}", own.patch + 1);
        assert_eq!(admits_0_8(&[">=", "0.8", &next]), Some(false));
    }

    #[test]
    fn unreadable() {
        for tokens in [
            &[][..],
            &["^"],
            &["0.8", ".0", "||"],
            &["||", "0.8"],
            &["0.8", ".0", ".1", ".2"],
            &["0.8", ".", "y"],
            &["0.8", "..", "1"],
            &["v1"],
            &["0.8", ".0", "-"],
            &["-", "0.8", ".0"],
        ] {
            assert_eq!(admits_0_8(tokens), None, "{tokens:?}");
        }
    }
}
