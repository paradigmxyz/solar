//! The `@custom:invariant` annotations of a while loop, translated into a source invariant over the
//! while route's source header.

use super::Fm;
use crate::leaves::{WhileHeader, Word};

const TAG: &str = "@custom:invariant";

/// The `@custom:invariant` texts of the `///` lines right above the loop that starts at byte
/// `start` of `src` (solc's AST `src` offset).
pub fn loop_annotations(src: &[u8], start: usize) -> Vec<String> {
    let Some(head) = src.get(..start) else { return vec![] };
    let text = String::from_utf8_lossy(head);
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The last piece is the loop's own line, up to the loop.
    lines.pop();
    let mut out = vec![];
    for line in lines.iter().rev() {
        let s = line.trim();
        let Some(rest) = s.strip_prefix("///") else { break };
        if let Some(t) = annotation_text(rest) {
            out.push(t);
        }
    }
    out.reverse();
    out
}

fn annotation_text(line: &str) -> Option<String> {
    let at = line.find(TAG)?;
    let after = &line[at + TAG.len()..];
    if !after.starts_with(char::is_whitespace) {
        return None;
    }
    let t = after.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn is_ident(t: &str) -> bool {
    let mut cs = t.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_number(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())
}

/// One conjunct `a op b` of locals or literals.
fn atom(s: &str) -> Option<(&str, &str, &str)> {
    let s = s.trim();
    for op in ["<=", ">=", "==", "<", ">"] {
        if let Some(at) = s.find(op) {
            // The first comparison wins, as the old grammar's left operand admits no operator.
            let first = ["<=", ">=", "==", "<", ">"].iter().filter_map(|o| s.find(o)).min()?;
            if at != first {
                continue;
            }
            let (a, b) = (s[..at].trim(), s[at + op.len()..].trim());
            let ok = |t: &str| is_ident(t) || is_number(t);
            return (ok(a) && ok(b)).then_some((a, op, b));
        }
    }
    None
}

/// The source invariant of the annotation texts over the source header's words: each conjunct
/// `a op b` of locals or literals, then, for every header word the step leaves alone, its equality
/// with its word before the loop (the frame the annotation omits). `None` when a conjunct is
/// outside this grammar or names no header word.
pub fn annotated_candidate(texts: &[String], nargs: u32, header: &WhileHeader) -> Option<Vec<Fm>> {
    let term = |t: &str| -> Option<Word> {
        if is_number(t) {
            return t.parse().ok().map(|n: alloy_primitives::U256| Word::lit(n));
        }
        header.names.iter().position(|x| x == t).map(|j| Word::arg(nargs + j as u32))
    };
    let mut inv = vec![];
    for text in texts {
        for part in text.split("&&") {
            let (a, op, b) = atom(part)?;
            let (a, b) = (term(a)?, term(b)?);
            inv.push(match op {
                "<=" => Fm::Le(a, b),
                "<" => Fm::Lt(a, b),
                ">=" => Fm::Le(b, a),
                ">" => Fm::Lt(b, a),
                _ => Fm::Eq(a, b),
            });
        }
    }
    for (j, (st, w0)) in header.steps.iter().zip(&header.inits).enumerate() {
        let h = Word::arg(nargs + j as u32);
        if *st == h {
            inv.push(Fm::Eq(h, w0.clone()));
        }
    }
    (!inv.is_empty()).then_some(inv)
}
