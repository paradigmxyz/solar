//! A frozen source closure's listing, `closure.json`: the entry, every file of the closure with
//! its SHA-256, the remappings the compile resolves imports with and the closure's digest
//! ([`manifest::closure_sha256`]). The driver writes it beside the closure's files and reads it
//! strictly; a `solc_ast` of a closure run carries it verbatim
//! ([`crate::source::SolcClosure::listing`]).

use crate::{
    Sha256,
    manifest::{self, Remapping, SourceFile},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Component, Path},
};

/// `closure.json`: the entry, every file of the closure with its SHA-256, the remappings the
/// compile resolves imports with, and the closure's digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Closure {
    /// The source solar compiles, relative to the closure's directory.
    pub entry: String,
    /// Every file of the closure, relative to the closure's directory, with its SHA-256, sorted
    /// by path.
    pub sources: Vec<SourceFile>,
    /// The remappings, in the order solar is given them.
    pub remappings: Vec<Remapping>,
    /// [`manifest::closure_sha256`] of `sources` and `remappings`.
    pub source_closure_sha256: Sha256,
}

impl Closure {
    /// Reads `closure.json` strictly: a key twice, a missing or an unknown field is refused.
    pub fn read(text: &str) -> serde_json::Result<Self> {
        crate::strict::from_str(text)
    }

    /// The text of `closure.json`: its keys sorted, two-space indented, ending with a newline.
    pub fn write(&self) -> String {
        let mut value = serde_json::to_value(self).expect("a closure serializes");
        crate::sort_keys(&mut value);
        let mut s = serde_json::to_string_pretty(&value).expect("a JSON value serializes");
        s.push('\n');
        s
    }

    /// The remappings as solar takes them on its command line: `[context:]prefix=path`.
    pub fn remapping_args(&self) -> Vec<String> {
        self.remappings.iter().map(remapping_arg).collect()
    }

    /// The listing's own errors, before its files are read: paths that are absolute or climb out
    /// (`..`), a path listed twice, an entry that is not listed and a digest that is not
    /// [`manifest::closure_sha256`] of the listed sources and remappings. Digests are lowercase
    /// hex by their type.
    pub fn check_listing(&self) -> Vec<String> {
        let mut why = Vec::new();
        if !is_plain(&self.entry, false) {
            why.push(format!("the entry {:?} is not a relative path inside closure/", self.entry));
        }
        let mut paths = BTreeSet::new();
        for s in &self.sources {
            if !is_plain(&s.path, false) {
                why.push(format!("source {:?} is not a relative path inside closure/", s.path));
            }
            if !paths.insert(s.path.as_str()) {
                why.push(format!("source {} is listed twice", s.path));
            }
        }
        for r in &self.remappings {
            if !is_plain(&r.path, true) {
                why.push(format!(
                    "remapping {} targets {:?}, not a relative path inside closure/",
                    remapping_arg(r),
                    r.path
                ));
            }
            if !r.context.is_empty() && !is_plain(&r.context, true) {
                why.push(format!(
                    "remapping {} has the context {:?}, not a relative path inside closure/",
                    remapping_arg(r),
                    r.context
                ));
            }
        }
        if !paths.contains(self.entry.as_str()) {
            why.push(format!("the entry {} is not listed among the sources", self.entry));
        }
        // NOTE: a path listed twice has no digest, and is refused above already.
        if let Ok(digest) = manifest::closure_sha256(&self.sources, &self.remappings)
            && digest != self.source_closure_sha256
        {
            why.push(format!(
                "source_closure_sha256 {} is not {digest}, the digest of the listed sources and remappings",
                self.source_closure_sha256
            ));
        }
        why
    }
}

/// A remapping as solar's command line spells it: `prefix=path`, or `context:prefix=path`.
pub fn remapping_arg(r: &Remapping) -> String {
    if r.context.is_empty() {
        format!("{}={}", r.prefix, r.path)
    } else {
        format!("{}:{}={}", r.context, r.prefix, r.path)
    }
}

/// Whether `path` is a plain relative path: not empty, not absolute, without `.`, `..` or empty
/// components, written exactly as its components joined by `/` (a trailing `/` allowed when
/// `dir`).
pub fn is_plain(path: &str, dir: bool) -> bool {
    let trimmed = if dir { path.strip_suffix('/').unwrap_or(path) } else { path };
    let p = Path::new(trimmed);
    !trimmed.is_empty()
        && !trimmed.contains('\\')
        && p.components().all(|c| matches!(c, Component::Normal(_)))
        && p.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
            == trimmed
}
