//! A frozen source closure: a copy of every file a compile reads (`closure/`) beside
//! `closure.json`, which lists each file with its SHA-256, the entry, the remappings and the
//! closure's digest ([`solar_certify_schema::manifest::closure_sha256`], the digest the stage
//! manifest records).
//!
//! `solar-certify run --closure DIR` refuses a closure before compiling it ([`check`]), copies it
//! into the run's inputs in the solidity-lean checkout and into the run's private directory
//! ([`copy`]), compiles the checkout's copy with its `closure/` as the working directory, and
//! requires the stage manifest to name exactly the listed files, remappings and digest
//! ([`check_manifest`]). The request names the private copy's entry as its source and binds the
//! closure's digest as its `source_closure_sha256`.

use crate::{Error, Result, util};
use solar_certify_schema::{
    Sha256,
    manifest::{Remapping, StageManifest},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub use solar_certify_schema::closure::{Closure, remapping_arg};

/// The closure's description, beside its files.
pub const CLOSURE_JSON: &str = "closure.json";

/// The directory that holds the closure's files, beside [`CLOSURE_JSON`].
pub const CLOSURE_DIR: &str = "closure";

/// Every regular file under `dir`, relative to it and spelled with `/`; a symbolic link or
/// another kind of file anywhere under it is a reason in `why`.
fn files_under(dir: &Path, rel: &str, files: &mut BTreeSet<String>, why: &mut Vec<String>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => return why.push(format!("cannot read {CLOSURE_DIR}/{rel}: {e}")),
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => return why.push(format!("cannot read {CLOSURE_DIR}/{rel}: {e}")),
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        match std::fs::symlink_metadata(entry.path()) {
            Err(e) => why.push(format!("cannot read {CLOSURE_DIR}/{path}: {e}")),
            Ok(m) if m.file_type().is_symlink() => {
                why.push(format!("{CLOSURE_DIR}/{path} is a symbolic link"))
            }
            Ok(m) if m.is_dir() => files_under(&entry.path(), &path, files, why),
            Ok(m) if m.is_file() => {
                files.insert(path);
            }
            Ok(_) => why.push(format!("{CLOSURE_DIR}/{path} is not a regular file")),
        }
    }
}

/// Refuses the closure in `dir` (`dir/closure.json` and `dir/closure/`) before anything compiles
/// it, with every reason: the listing's own errors ([`Closure::check_listing`]), a symbolic link
/// anywhere under `closure/` (or `closure/` or `closure.json` being one), a listed file that is
/// missing or has another SHA-256, and a file under `closure/` that is not listed. Returns the
/// closure and the bytes of `closure.json`.
pub fn check(dir: &Path) -> Result<(Closure, Vec<u8>)> {
    let json = dir.join(CLOSURE_JSON);
    let files = dir.join(CLOSURE_DIR);
    for (path, name) in [(&json, CLOSURE_JSON), (&files, CLOSURE_DIR)] {
        match std::fs::symlink_metadata(path) {
            Err(_) => {
                return Err(Error::refused(format!("{} holds no {name}", dir.display())));
            }
            Ok(m) if m.file_type().is_symlink() => {
                return Err(Error::refused(format!(
                    "the source closure is refused: {name} is a symbolic link"
                )));
            }
            Ok(_) => {}
        }
    }
    let bytes = util::read(&json)?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| Error::refused(format!("{CLOSURE_JSON} is not UTF-8")))?;
    let closure =
        Closure::read(&text).map_err(|e| Error::refused(format!("{CLOSURE_JSON}: {e}")))?;
    let mut why = closure.check_listing();
    let mut present = BTreeSet::new();
    if files.is_dir() {
        files_under(&files, "", &mut present, &mut why);
    } else {
        why.push(format!("{CLOSURE_DIR} is not a directory"));
    }
    let listed: BTreeMap<&str, Sha256> =
        closure.sources.iter().map(|s| (s.path.as_str(), s.sha256)).collect();
    for (path, sha) in &listed {
        if !present.contains(*path) {
            why.push(format!("{CLOSURE_JSON} lists {path}, which {CLOSURE_DIR}/ does not hold"));
            continue;
        }
        let found = util::sha256_file(&files.join(path))?;
        if found != *sha {
            why.push(format!("{CLOSURE_DIR}/{path} has SHA-256 {found}, not the listed {sha}"));
        }
    }
    for path in present.iter().filter(|p| !listed.contains_key(p.as_str())) {
        why.push(format!("{CLOSURE_DIR}/{path} is not listed in {CLOSURE_JSON}"));
    }
    if why.is_empty() {
        Ok((closure, bytes))
    } else {
        Err(Error::refused(format!("the source closure is refused: {}", why.join("; "))))
    }
}

/// Copies the checked closure of `from` into `to` (which must not hold one): `closure.json` as
/// it was read, and each listed file read once, its bytes hashed against the listing before they
/// are written, so a file changed after [`check`] is never compiled. The copy is checked again.
pub fn copy(from: &Path, to: &Path) -> Result<Closure> {
    let (closure, json) = check(from)?;
    if to.join(CLOSURE_DIR).symlink_metadata().is_ok()
        || to.join(CLOSURE_JSON).symlink_metadata().is_ok()
    {
        return Err(Error::refused(format!("{} already holds a closure", to.display())));
    }
    for s in &closure.sources {
        let bytes = util::read(&from.join(CLOSURE_DIR).join(&s.path))?;
        let found = util::sha256(&bytes);
        if found != s.sha256 {
            return Err(Error::refused(format!(
                "{CLOSURE_DIR}/{} changed while it was copied: SHA-256 {found}, not the listed {}",
                s.path, s.sha256
            )));
        }
        util::write(&to.join(CLOSURE_DIR).join(&s.path), &bytes)?;
    }
    util::write(&to.join(CLOSURE_JSON), &json)?;
    let (copied, _) = check(to)?;
    if copied != closure {
        return Err(Error::refused(format!("the copy of {CLOSURE_JSON} is not the original")));
    }
    Ok(closure)
}

/// Removes the closure a run copied into `dir` before (`closure.json` and `closure/`), never
/// following a symbolic link: a missing one is nothing to remove.
pub fn remove(dir: &Path) -> Result<()> {
    let files = dir.join(CLOSURE_DIR);
    match std::fs::symlink_metadata(&files) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(&files)
            .map_err(|e| Error::io(format!("removing {}", files.display()), e))?,
        Ok(_) => std::fs::remove_file(&files)
            .map_err(|e| Error::io(format!("removing {}", files.display()), e))?,
        Err(_) => {}
    }
    let json = dir.join(CLOSURE_JSON);
    match std::fs::remove_file(&json) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(Error::io(format!("removing {}", json.display()), e))
        }
        _ => Ok(()),
    }
}

/// After the compile: the stage manifest must name exactly the closure's files with their
/// digests (a file read outside the list fails), its remappings in order, and its digest. A
/// closure or a manifest of no source, and a manifest without the entry, are refused.
pub fn check_manifest(manifest: &StageManifest, closure: &Closure) -> Result<()> {
    let mut why = Vec::new();
    // At least one source, the entry: a closure and a manifest of none agree having compared
    // nothing.
    if closure.sources.is_empty() {
        why.push(format!("{CLOSURE_JSON} lists no source"));
    }
    if manifest.sources.is_empty() {
        why.push("the stage manifest names no source".to_string());
    }
    if !manifest.sources.iter().any(|s| s.path == closure.entry) {
        why.push(format!("the stage manifest does not name the entry {}", closure.entry));
    }
    let read: BTreeSet<(&str, Sha256)> =
        manifest.sources.iter().map(|s| (s.path.as_str(), s.sha256)).collect();
    let listed: BTreeSet<(&str, Sha256)> =
        closure.sources.iter().map(|s| (s.path.as_str(), s.sha256)).collect();
    for (path, sha) in read.difference(&listed) {
        why.push(format!("the compile read {path} ({sha}), which {CLOSURE_JSON} does not list"));
    }
    for (path, sha) in listed.difference(&read) {
        why.push(format!("{CLOSURE_JSON} lists {path} ({sha}), which the compile did not read"));
    }
    if read.len() != manifest.sources.len() {
        why.push("the stage manifest names a source twice".to_string());
    }
    if manifest.remappings != closure.remappings {
        let args = |rs: &[Remapping]| rs.iter().map(remapping_arg).collect::<Vec<_>>();
        why.push(format!(
            "the compile's remappings are {:?}, not {CLOSURE_JSON}'s {:?}",
            args(&manifest.remappings),
            args(&closure.remappings)
        ));
    }
    match manifest.source_closure_sha256 {
        Some(d) if d == closure.source_closure_sha256 => {}
        d => why.push(format!(
            "the stage manifest's source_closure_sha256 is {}, not {CLOSURE_JSON}'s {}",
            d.map_or_else(|| "null".to_string(), |d| d.to_string()),
            closure.source_closure_sha256
        )),
    }
    if why.is_empty() {
        Ok(())
    } else {
        Err(Error::refused(format!(
            "the manifest does not match the source closure: {}",
            why.join("; ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use solar_certify_schema::{
        Body,
        manifest::{self, SourceFile},
    };

    fn sf(path: &str, bytes: &[u8]) -> SourceFile {
        SourceFile { path: path.into(), sha256: util::sha256(bytes) }
    }

    /// The stage manifest fixture and the closure of exactly its sources.
    fn fixture() -> (StageManifest, Closure) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-schema/tests/fixtures/stage_manifest.json");
        let manifest = StageManifest::read(&util::read_to_string(&path).unwrap()).unwrap();
        let closure = Closure {
            entry: manifest.sources[0].path.clone(),
            sources: manifest.sources.clone(),
            remappings: manifest.remappings.clone(),
            source_closure_sha256: manifest.source_closure_sha256.unwrap(),
        };
        (manifest, closure)
    }

    /// A closure of `Entry.sol` importing `lib/Lib.sol`, written into `dir`.
    fn write_closure(dir: &Path) -> Closure {
        let files: [(&str, &[u8]); 2] = [
            ("Entry.sol", b"import \"./lib/Lib.sol\";\ncontract E is L {}\n"),
            ("lib/Lib.sol", b"contract L {}\n"),
        ];
        let sources: Vec<SourceFile> = files.iter().map(|(p, b)| sf(p, b)).collect();
        let closure = Closure {
            entry: "Entry.sol".into(),
            source_closure_sha256: manifest::closure_sha256(&sources, &[]).unwrap(),
            sources,
            remappings: vec![],
        };
        for (p, b) in files {
            util::write(&dir.join(CLOSURE_DIR).join(p), b).unwrap();
        }
        util::write(&dir.join(CLOSURE_JSON), closure.write()).unwrap();
        closure
    }

    /// After the compile, the export must have read exactly the listed files, with the listed
    /// remappings and digest: a file read outside the list, one listed and not read, other
    /// remappings and another or no digest are each refused.
    #[test]
    fn the_export_reads_the_closure_only() {
        let (manifest, closure) = fixture();
        check_manifest(&manifest, &closure).unwrap();
        let refusal =
            |m: &StageManifest, c: &Closure| check_manifest(m, c).unwrap_err().to_string();
        let mut outside = manifest.clone();
        outside.sources.push(sf("/elsewhere/Other.sol", b"other"));
        let mut unread = closure.clone();
        unread.sources.push(sf("Unused.sol", b"unused"));
        let mut remapped = manifest.clone();
        remapped.remappings.push(Remapping {
            context: String::new(),
            prefix: "x/".into(),
            path: "lib/".into(),
        });
        let mut undigested = manifest.clone();
        undigested.source_closure_sha256 = None;
        let mut twice = manifest.clone();
        twice.sources.push(manifest.sources[0].clone());
        let lines = [
            refusal(&outside, &closure),
            refusal(&manifest, &unread),
            refusal(&remapped, &closure),
            refusal(&undigested, &closure),
            refusal(&twice, &closure),
        ];
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
the manifest does not match the source closure: the compile read /elsewhere/Other.sol (d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa), which closure.json does not list
the manifest does not match the source closure: closure.json lists Unused.sol (febe1d741b49e5a9c31526728d8c5134a803adfc4c04c4f052673722ed85597e), which the compile did not read
the manifest does not match the source closure: the compile's remappings are ["x/=lib/"], not closure.json's []
the manifest does not match the source closure: the stage manifest's source_closure_sha256 is null, not closure.json's 5d2d9e11b8fe1fa64f3db07e4f36703f41f05f25a180329ce99818e175cf10e9
the manifest does not match the source closure: the stage manifest names a source twice
"#]]
        );
    }

    /// A manifest and a closure that agree on no source are refused: both of no source, and a
    /// manifest without the closure's entry (one the closure does not list either).
    #[test]
    fn the_export_reads_the_entry() {
        let (manifest, closure) = fixture();
        let refusal =
            |m: &StageManifest, c: &Closure| check_manifest(m, c).unwrap_err().to_string();
        let (mut no_sources, mut none_listed) = (manifest.clone(), closure.clone());
        no_sources.sources.clear();
        none_listed.sources.clear();
        let other_entry = Closure { entry: "Other.sol".into(), ..closure };
        let lines = [refusal(&no_sources, &none_listed), refusal(&manifest, &other_entry)];
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
the manifest does not match the source closure: closure.json lists no source; the stage manifest names no source; the stage manifest does not name the entry Entry.sol
the manifest does not match the source closure: the stage manifest does not name the entry Other.sol
"#]]
        );
    }

    /// A closure on disk is checked whole before anything compiles it: a listed file changed or
    /// missing, a file it does not list and a symbolic link under `closure/` are each refused,
    /// and a checked closure copies with its listing and every file, refused where one is already.
    #[test]
    fn closures_on_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let at = |n: &str| {
            let d = tmp.path().join(n);
            write_closure(&d);
            d
        };
        let good = at("good");
        let (closure, json) = check(&good).unwrap();
        assert_eq!(json, util::read(&good.join(CLOSURE_JSON)).unwrap());
        let copied = tmp.path().join("copied");
        assert_eq!(copy(&good, &copied).unwrap(), closure);
        for s in &closure.sources {
            assert_eq!(
                util::sha256_file(&copied.join(CLOSURE_DIR).join(&s.path)).unwrap(),
                s.sha256
            );
        }
        let again = copy(&good, &copied).unwrap_err().to_string();
        remove(&copied).unwrap();
        assert!(!copied.join(CLOSURE_DIR).exists() && !copied.join(CLOSURE_JSON).exists());
        copy(&good, &copied).unwrap();

        let changed = at("changed");
        util::write(&changed.join("closure/lib/Lib.sol"), b"contract L { uint x; }\n").unwrap();
        let missing = at("missing");
        std::fs::remove_file(missing.join("closure/lib/Lib.sol")).unwrap();
        let unlisted = at("unlisted");
        util::write(&unlisted.join("closure/Extra.sol"), b"contract X {}\n").unwrap();
        let linked = at("linked");
        std::os::unix::fs::symlink("Entry.sol", linked.join("closure/Link.sol")).unwrap();
        let lines: Vec<String> = [&changed, &missing, &unlisted, &linked]
            .iter()
            .map(|d| check(d).unwrap_err().to_string())
            .chain([again.replace(&tmp.path().display().to_string(), "[TMP]")])
            .collect();
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
the source closure is refused: closure/lib/Lib.sol has SHA-256 2855e6d49a28746d01a5462d1acf8adbf84bc0798c903dc6717e6c57c53162e5, not the listed b0084dc6dc18378db5024288bbecee503af3db333e8da91ffc3695093ad9c58c
the source closure is refused: closure.json lists lib/Lib.sol, which closure/ does not hold
the source closure is refused: closure/Extra.sol is not listed in closure.json
the source closure is refused: closure/Link.sol is a symbolic link
[TMP]/copied already holds a closure
"#]]
        );
    }
}
