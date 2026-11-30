use std::{env, io::Read, path::Path};

#[cfg(feature = "version")]
use std::process::Command;

const SOLC_VERSION_FALLBACK: &str = "0.8.39";
#[cfg(feature = "version")]
const VERSION_UNKNOWN: &str = "unknown";
#[cfg(feature = "version")]
const VERGEN_IDEMPOTENT_OUTPUT: &str = "VERGEN_IDEMPOTENT_OUTPUT";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let solc_version = solc_version();
    println!("cargo:rustc-env=SOLC_SEMVER_VERSION={solc_version}");

    #[cfg(feature = "version")]
    emit_version(&solc_version)?;

    Ok(())
}

#[cfg(feature = "version")]
fn emit_version(solc_version: &str) -> Result<(), Box<dyn std::error::Error>> {
    // Read before `smolgen` sets the `VERGEN_*` variables in this process.
    let overrides = overrides();
    let cargo = smolgen::Cargo::builder().features(true).target_triple(true).build();
    let build = smolgen::Build::builder().build_timestamp(true).build();
    // The commit and tree state a build records must be exact in every profile, so this script
    // reruns, and every crate above this one rebuilds, whenever HEAD, the branch it names, the
    // packed refs or the index change (`watch_git`).
    watch_git();
    let git = smolgen::Gitcl::builder()
        .describe(true, false, None)
        // Untracked files do not change the build, so they must not make a release build `-dev`.
        .dirty(false)
        .sha(false)
        .vcs_info_fallback(true)
        .rerun_on_head_change(true)
        .build();
    smolgen::Emitter::new()
        .default_on_error()
        .add_instructions(&cargo)?
        .add_instructions(&build)?
        .add_instructions(&git)?
        .emit_and_set()?;

    // A provenance build takes its commit from git alone: the variables that would stand in for
    // it (`OVERRIDES`) are what a builder sets, not what the checkout holds.
    let provenance = provenance_tracking();
    let head = git_head();
    let sha = match (provenance, &head) {
        (true, Some(head)) => head.clone(),
        (true, None) => VERSION_UNKNOWN.to_string(),
        (false, _) => vergen_env("VERGEN_GIT_SHA"),
    };
    // solc uses 8 hex digits, and tools match `commit\.[0-9a-f]{8}`.
    let sha_short = sha.get(..8).unwrap_or(&sha);

    let version = env::var("CARGO_PKG_VERSION").unwrap();

    // `git describe --tags` prints the tag only on a tagged commit. Builds without Git metadata,
    // such as from a published crate, report unknown and come from a release. Without reachable
    // tags, `--always` prints the bare SHA, as in Cargo git checkouts.
    let describe = vergen_env("VERGEN_GIT_DESCRIBE");
    let tag = format!("v{version}");
    let is_release_checkout = describe == VERSION_UNKNOWN
        || describe == tag
        || (sha.starts_with(&describe) && is_cargo_checkout_of(&tag, &sha));
    let is_dev = vergen_env("VERGEN_GIT_DIRTY") == "true" || !is_release_checkout;
    let version_suffix = if is_dev { "-dev" } else { "" };

    let version_suffixed = format!("{version}{version_suffix}");
    println!("cargo:rustc-env=SOLAR_VERSION={version_suffixed}");

    let solar_long_version = format!("{version_suffixed}+commit.{sha_short}");
    println!("cargo:rustc-env=SHORT_VERSION={solar_long_version}");

    let solc_compat_version = format!("{solc_version}+commit.{sha_short}.solar.{version_suffixed}");
    println!("cargo:rustc-env=SOLC_COMPAT_VERSION={solc_compat_version}");

    let timestamp = env::var("VERGEN_BUILD_TIMESTAMP").unwrap();

    // The profile is the directory above `build`: `target/[<triple>/]<profile>/build/...`.
    let out_dir = env::var("OUT_DIR").unwrap();
    let profile = out_dir
        .rsplit(std::path::MAIN_SEPARATOR)
        .skip_while(|&c| c != "build")
        .nth(1)
        .unwrap_or(VERSION_UNKNOWN);

    // What a build's provenance records: the full commit as git names it, empty outside git,
    // whether no source had changes, the overrides that were set, and the profile. An override
    // makes the tree dirty, since what the build reports no longer comes from the checkout.
    let full_sha = head.unwrap_or_default();
    println!("cargo:rustc-env=SOLAR_COMMIT_SHA={full_sha}");
    let tree_clean =
        provenance && overrides.is_empty() && !full_sha.is_empty() && sources_clean() == Some(true);
    if provenance && !overrides.is_empty() {
        println!(
            "cargo:warning={PROVENANCE_ENV}: {} set; the build records a dirty tree",
            overrides.join(", ")
        );
    }
    println!("cargo:rustc-env=SOLAR_TREE_CLEAN={tree_clean}");
    println!("cargo:rustc-env=SOLAR_PROVENANCE_OVERRIDES={}", overrides.join(","));
    println!("cargo:rustc-env=SOLAR_BUILD_PROVENANCE_TRACKED={provenance}");
    println!("cargo:rustc-env=SOLAR_BUILD_PROFILE={profile}");

    let mut cargo_features = env::var("VERGEN_CARGO_FEATURES").unwrap();
    let ignore = ["clap", "version", "serde"];
    for feature in ignore {
        cargo_features = cargo_features
            .replace(&format!(",{feature}"), "")
            .replace(&format!("{feature},"), "")
            .replace(feature, "");
    }
    let long_version = format!(
        "{solar_long_version}\n\
         Solidity Version: {solc_version}\n\
         Solc-Compatible Version: {solc_compat_version}\n\
         Commit SHA: {sha}\n\
         Build Timestamp: {timestamp}\n\
         Build Features: {cargo_features}\n\
         Build Profile: {profile}",
    );
    assert_eq!(long_version.lines().count(), 7); // `version.rs` must be updated as well.
    for (i, line) in long_version.lines().enumerate() {
        println!("cargo:rustc-env=LONG_VERSION{i}={line}");
    }

    let solc_long_version = format!(
        "the Solidity compiler\n\
         Version: {solc_compat_version}",
    );
    assert_eq!(solc_long_version.lines().count(), 2); // `version.rs` must be updated as well.
    for (i, line) in solc_long_version.lines().enumerate() {
        println!("cargo:rustc-env=SOLC_LONG_VERSION{i}={line}");
    }

    Ok(())
}

/// Reruns this script when the commit or the state of the index can change: the worktree's
/// `HEAD`, its reflog and index, the ref `HEAD` names, and the packed refs. A linked worktree
/// has its own `HEAD` and index in its git directory and shares refs in the common directory.
/// Outside git, nothing is watched.
// NOTE: an edit that is not yet staged changes none of these; only a provenance build
// (`provenance_tracking`) also watches the sources, and only it may claim a clean tree.
#[cfg(feature = "version")]
fn watch_git() {
    let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") else { return };
    let manifest_dir = Path::new(&manifest_dir);
    let rev_parse = |arg: &str| {
        let output = git(manifest_dir).args(["rev-parse", arg]).output().ok()?;
        let path = String::from_utf8(output.stdout).ok()?;
        let path = Path::new(path.trim());
        (output.status.success() && !path.as_os_str().is_empty()).then(|| manifest_dir.join(path))
    };
    let (Some(git_dir), Some(common_dir)) = (rev_parse("--git-dir"), rev_parse("--git-common-dir"))
    else {
        return;
    };
    let head = git_dir.join("HEAD");
    let mut watched = vec![
        head.clone(),
        git_dir.join("index"),
        git_dir.join("logs/HEAD"),
        common_dir.join("packed-refs"),
    ];
    let mut text = String::new();
    if std::fs::File::open(&head).and_then(|mut file| file.read_to_string(&mut text)).is_ok()
        && let Some(name) = text.trim().strip_prefix("ref: ")
    {
        watched.push(common_dir.join(name));
        watched.push(git_dir.join(name));
    }
    for path in watched {
        // A missing path would rerun this script on every build.
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

/// The switch that makes a build record whether its sources were clean.
#[cfg(feature = "version")]
const PROVENANCE_ENV: &str = "SOLAR_BUILD_PROVENANCE";

/// The sources a provenance build watches and checks: everything the compiler is built from.
#[cfg(feature = "version")]
const SOURCES: &[&str] = &["crates", "Cargo.toml", "Cargo.lock", ".cargo", "rust-toolchain.toml"];

/// Whether this build tracks its provenance (`SOLAR_BUILD_PROVENANCE=1`, which the
/// certification driver sets when it builds solar). Only such a build watches its sources, so
/// that the tree state it records is computed afresh whenever one of them changes, and only it
/// may record a clean tree; any other build records a dirty one.
#[cfg(feature = "version")]
fn provenance_tracking() -> bool {
    println!("cargo:rerun-if-env-changed={PROVENANCE_ENV}");
    if env::var_os(PROVENANCE_ENV).is_none_or(|value| value != "1") {
        return false;
    }
    let Some(root) = workspace_root() else { return true };
    for source in SOURCES {
        let path = root.join(source);
        // A missing path would rerun this script on every build.
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    true
}

/// The workspace root, two levels above this crate.
#[cfg(feature = "version")]
fn workspace_root() -> Option<std::path::PathBuf> {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").ok()?;
    Some(Path::new(&manifest_dir).parent()?.parent()?.to_path_buf())
}

/// Whether the sources (`SOURCES`) have no change from `HEAD`: no modified, staged, deleted or
/// untracked file among them. `None` when git cannot tell.
#[cfg(feature = "version")]
fn sources_clean() -> Option<bool> {
    let root = workspace_root()?;
    let output = git(&root)
        .args(["status", "--porcelain", "--untracked-files=all", "--"])
        .args(SOURCES)
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout.is_empty())
}

/// The variables that stand in for what git says of a build: `smolgen` takes the commit, the
/// tree state and the description from the `VERGEN_GIT_*` ones when they are set, and the
/// `SOLAR_*` ones are what this script emits. Any of them set makes a provenance build record
/// a dirty tree, and `version::provenance_overrides` lists them.
#[cfg(feature = "version")]
const OVERRIDES: &[&str] = &[
    "VERGEN_GIT_SHA",
    "VERGEN_GIT_DIRTY",
    "VERGEN_GIT_DESCRIBE",
    "SOLAR_COMMIT_SHA",
    "SOLAR_TREE_CLEAN",
    "SOLAR_BUILD_PROVENANCE_TRACKED",
    "SOLAR_BUILD_PROFILE",
    "SOLAR_PROVENANCE_OVERRIDES",
];

/// The variables of [`OVERRIDES`] that are set, in its order.
#[cfg(feature = "version")]
fn overrides() -> Vec<&'static str> {
    OVERRIDES
        .iter()
        .copied()
        .filter(|name| {
            println!("cargo:rerun-if-env-changed={name}");
            env::var_os(name).is_some()
        })
        .collect()
}

/// The commit `HEAD` names, 40 lowercase hex digits, from git itself; `None` outside git.
#[cfg(feature = "version")]
fn git_head() -> Option<String> {
    let root = workspace_root()?;
    let output = git(&root).args(["rev-parse", "--verify", "HEAD^{commit}"]).output().ok()?;
    let head = String::from_utf8(output.stdout).ok()?;
    let head = head.trim();
    (output.status.success() && head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| head.to_ascii_lowercase())
}

/// A git command run in `dir` without the `GIT_*` variables of the environment, which could
/// point it at another repository, index or work tree.
#[cfg(feature = "version")]
fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir);
    for (name, _) in env::vars_os() {
        if name.to_str().is_some_and(|name| name.starts_with("GIT_")) {
            command.env_remove(name);
        }
    }
    command
}

#[cfg(feature = "version")]
fn vergen_env(key: &str) -> String {
    match env::var(key) {
        Ok(value) if value != VERGEN_IDEMPOTENT_OUTPUT => value,
        _ => VERSION_UNKNOWN.to_string(),
    }
}

/// Returns whether this is a Cargo git dependency pinned to `tag` at commit `sha`.
///
/// Cargo checks out git dependencies without tags. When it resolves a `tag = "..."` dependency, it
/// fetches the tag into `refs/remotes/origin/tags/<tag>` of its local git database, which is the
/// checkout's `origin`; only the `file` protocol is allowed, so other remotes fail without network
/// access. A locked build with an empty cache fetches only the commit instead, but the dependent's
/// `Cargo.lock` records the pin as `?tag=<tag>#<sha>`. It sits above `OUT_DIR` when the target
/// directory is in the workspace, or above `PWD` when Cargo runs from the workspace with the
/// target directory elsewhere.
#[cfg(feature = "version")]
fn is_cargo_checkout_of(tag: &str, sha: &str) -> bool {
    let tag_ref = format!("refs/remotes/origin/tags/{tag}");
    let peeled = format!("{tag_ref}^{{}}");
    let in_origin = Command::new("git")
        .args(["ls-remote", "origin", &format!("{tag_ref}*")])
        .env("GIT_ALLOW_PROTOCOL", "file")
        .output()
        .is_ok_and(|output| {
            // Annotated tags list the peeled commit as `<tag>^{}`.
            String::from_utf8_lossy(&output.stdout).lines().any(|line| {
                line.split_once('\t')
                    .is_some_and(|(id, name)| id == sha && (name == tag_ref || name == peeled))
            })
        });

    let pin = format!("?tag={tag}#{sha}\"");
    let dirs = [env::var_os("OUT_DIR"), env::var_os("PWD")];
    in_origin
        || dirs.iter().flatten().flat_map(|dir| Path::new(dir).ancestors()).any(|dir| {
            let mut lock = String::new();
            std::fs::File::open(dir.join("Cargo.lock"))
                .and_then(|mut file| file.read_to_string(&mut lock))
                .is_ok_and(|_| lock.contains(&pin))
        })
}

fn solc_version() -> String {
    let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") else {
        return SOLC_VERSION_FALLBACK.to_string();
    };
    let solc_dir = Path::new(&manifest_dir).join("../../testdata/solidity");

    // A missing path would rerun the build script on every build.
    let cmake = solc_dir.join("CMakeLists.txt");
    let watched = if cmake.exists() { cmake.as_path() } else { Path::new("build.rs") };
    println!("cargo:rerun-if-changed={}", watched.display());

    solc_version_from_cmake(&solc_dir).unwrap_or_else(|_| SOLC_VERSION_FALLBACK.to_string())
}

fn solc_version_from_cmake(dir: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let mut cmake = String::new();
    std::fs::File::open(dir.join("CMakeLists.txt"))?.read_to_string(&mut cmake)?;
    for line in cmake.lines() {
        let line = line.trim();
        if let Some(version) = line.strip_prefix("set(PROJECT_VERSION \"")
            && let Some(version) = version.strip_suffix("\")")
        {
            return Ok(version.to_string());
        }
    }
    Err("failed to determine solc version from CMakeLists.txt".into())
}
