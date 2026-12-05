//! The binding gate: an exact inventory of compiles and the stage pairs bound from them, and the
//! driver's report of checking every one of them.
//!
//! The gate fails closed: an inventory entry without a result, a failed check, a stale or
//! substituted import, or a failed compile that left bindable files fails the whole report.
//!
//! What a pair must show before the gate reports it passed: the checker run is the pinned
//! executable ([`Checker::executable_sha256`]); its report lists, as `probes.imports`, exactly
//! the pair's two stage files, each with the digest the job's own export recorded, and, as
//! `probes.package_imports`, every Lean file it loaded with its digest, whose
//! [`crate::manifest::closure_sha256`] (no remappings) is [`Checker::imports_sha256`]; and every
//! theorem of [`Checker::theorems`] is `checked`, with axioms within `propext`,
//! `Classical.choice` and `Quot.sound`, and with its statement exactly the inventory's, with
//! `{before}` and `{after}` replaced by the names of the pair's two stage definitions.
//! [`BindingReport::check_against`] checks a report against its inventory.

use crate::{Sha256, run::Admission};
use serde::{Deserialize, Serialize};

/// What a job's source is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum InputKind {
    /// Solidity.
    Sol,
    /// MIR text.
    Mir,
}

/// What a job's compile must do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    /// Compile and export every stage.
    Compiles,
    /// Fail, leaving no bindable file.
    Fails,
}

/// One compile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// Its id, unique in the inventory.
    pub id: String,
    /// The source, relative to the inventory.
    pub source: String,
    /// The source's SHA-256.
    pub source_sha256: Sha256,
    /// What the source is.
    pub input: InputKind,
    /// The contract whose stages are bound.
    pub contract: String,
    /// The solar options, beside the export flags the driver adds.
    pub options: Vec<String>,
    /// What the compile must do.
    pub expect: Expect,
    /// The source closure's digest the compile must read, when the inventory pins it
    /// (`manifest::closure_sha256`).
    pub source_closure_sha256: Option<Sha256>,
    /// Every file of the closure with its digest, relative to the inventory, which the gate hashes
    /// on disk before compiling and the export's `sources` must equal. For a job that
    /// must fail, the top-level source only.
    pub sources: Vec<crate::manifest::SourceFile>,
}

/// A pass's input and output stage, bound by a Lean theorem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Pair {
    /// Its id, unique in the inventory.
    pub id: String,
    /// The job whose export holds both stages.
    pub job: String,
    /// The pass.
    pub pass: String,
    /// The pass's invocation in its pipeline.
    pub pass_run: u32,
    /// The input stage's document, as the stage manifest names it.
    pub previous: String,
    /// The output stage's document.
    pub file: String,
    /// The Lean module that binds them.
    pub module: String,
    /// The binding theorem.
    pub theorem: String,
}

/// The compiler every job must be compiled with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ExpectedCompiler {
    /// The commit, 40 hex digits.
    pub commit: String,
    /// The binary's SHA-256: the gate runs only a binary with exactly these bytes.
    pub binary_sha256: Sha256,
}

/// A theorem the checker must report checked for every pair.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ExpectedTheorem {
    /// Its name (`WPGatePair.refines`).
    pub name: String,
    /// Its exact proposition as the checker prints it, with `{before}` and `{after}` standing for
    /// the pair's two stage definitions.
    pub statement: String,
}

/// The pinned Lean checker of each pair: its package, executable and import closure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Checker {
    /// The package's repository.
    pub repository: String,
    /// The package's commit.
    pub commit: String,
    /// The SHA-256 of the checker executable the gate runs.
    pub executable_sha256: Sha256,
    /// The digest of the Lean files the checker imports, as it reports them for each pair
    /// (`manifest::closure_sha256` over those files, without remappings).
    pub imports_sha256: Sha256,
    /// The theorems every pair's report must hold checked, with exactly these statements.
    pub theorems: Vec<ExpectedTheorem>,
}

/// What the gate observed of the checker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CheckerObserved {
    /// The executable's SHA-256, read before the first pair and after the last.
    pub executable_sha256: Sha256,
    /// The digest of the import closure every pair's report gave.
    pub imports_sha256: Sha256,
}

/// A commit a run is based on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Base {
    /// The repository.
    pub repository: String,
    /// The commit.
    pub commit: String,
}

/// A patch allowed on top of the bases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AllowedPatch {
    /// The repository it applies to.
    pub repository: String,
    /// The commit it is.
    pub commit: String,
    /// Its title.
    pub title: String,
}

/// The exact set of jobs and pairs a binding run must check: nothing more, nothing less.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BindingInventory {
    /// The bases.
    pub bases: Vec<Base>,
    /// The patches allowed on them.
    pub allowed_patches: Vec<AllowedPatch>,
    /// The compiler.
    pub compiler: ExpectedCompiler,
    /// The Lean checker of each pair.
    pub checker: Checker,
    /// The compiles.
    pub jobs: Vec<Job>,
    /// The pairs.
    pub pairs: Vec<Pair>,
}

/// A stage document as a job's export holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StageDigest {
    /// The document.
    pub file: String,
    /// Its SHA-256.
    pub sha256: Sha256,
}

/// What binds a job's export together: compiler, source, options, stages and runtime.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DigestChain {
    /// The compiler's commit.
    pub compiler_commit: String,
    /// The compiler binary's SHA-256.
    pub compiler_sha256: Sha256,
    /// Whether the compiler's tree was clean.
    pub compiler_tree_clean: bool,
    /// The source's SHA-256.
    pub source_sha256: Sha256,
    /// The SHA-256 of the options, one per line.
    pub options_sha256: Sha256,
    /// The stage manifest's SHA-256.
    pub stage_manifest_sha256: Sha256,
    /// Every stage document, in order.
    pub stages: Vec<StageDigest>,
    /// The runtime bytecode's SHA-256.
    pub runtime_sha256: Sha256,
    /// Every source the compile read, imports included.
    pub sources: Vec<crate::manifest::SourceFile>,
    /// The remappings it resolved imports with.
    pub remappings: Vec<crate::manifest::Remapping>,
    /// The digest of that closure.
    pub source_closure_sha256: Option<Sha256>,
}

/// What became of one check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// It held.
    Pass,
    /// It did not.
    Fail,
}

/// One job's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct JobResult {
    /// The job.
    pub job: String,
    /// The compile's exit status.
    pub exit: i32,
    /// Whether the output directory was new and empty before the compile.
    pub fresh_output: bool,
    /// The digest chain, for a job that compiled.
    pub chain: Option<DigestChain>,
    /// Bindable files a failed compile left, which must be none.
    pub leftovers: Vec<String>,
    /// The outcome.
    pub outcome: Outcome,
    /// Why it failed.
    pub why: Vec<String>,
}

/// An artifact a binding module imported, as Lean read it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ImportDigest {
    /// The artifact.
    pub path: String,
    /// The SHA-256 of the bytes read.
    pub sha256: Sha256,
}

/// One pair's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PairResult {
    /// The pair.
    pub pair: String,
    /// The input stage's SHA-256 in the job's export.
    pub previous_sha256: Option<Sha256>,
    /// The output stage's SHA-256 in the job's export.
    pub file_sha256: Option<Sha256>,
    /// What the binding module imported, each checked against the export.
    pub imports: Vec<ImportDigest>,
    /// Whether it was elaborated with a build directory of its own run.
    pub fresh_imports: bool,
    /// The SHA-256 of the Lean report the outcome rests on.
    pub lean_report_sha256: Option<Sha256>,
    /// The outcome.
    pub outcome: Outcome,
    /// Why it failed.
    pub why: Vec<String>,
}

/// A refusing control: an edited input the gate must refuse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ControlResult {
    /// The control (`omitted-pair`, `stale-import`, `substituted-import`,
    /// `failed-compile-leftover`, `stage0-mislabelled`...).
    pub control: String,
    /// What it edits, in words.
    pub edit: String,
    /// Whether the gate refused it, as it must.
    pub refused: bool,
    /// The gate's reason.
    pub why: Vec<String>,
}

/// The binding gate's report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BindingReport {
    /// The inventory's SHA-256.
    pub inventory_sha256: Sha256,
    /// The bases, as the inventory names them and as checked.
    pub bases: Vec<Base>,
    /// The patches allowed on them.
    pub allowed_patches: Vec<AllowedPatch>,
    /// The checker as observed, when the run reached it.
    pub checker: Option<CheckerObserved>,
    /// Each memory-capped unit the run admitted, one record per invocation, named by its run,
    /// control, job and step.
    pub admission: Vec<Admission>,
    /// Every job's result, in inventory order.
    pub jobs: Vec<JobResult>,
    /// Every pair's result, in inventory order.
    pub pairs: Vec<PairResult>,
    /// The refusing controls.
    pub controls: Vec<ControlResult>,
    /// Whether everything held: every job and pair passed, none was omitted, every control was
    /// refused.
    pub ok: bool,
    /// The driver's exit status: 0 only when `ok`.
    pub exit: i32,
    /// Why the run failed outside any one job, pair or control: the inventory, the bases or the
    /// admission.
    pub why: Vec<String>,
}

impl BindingReport {
    /// Whether this report is consistent with the inventory it claims to check, as a success
    /// must be: the exit status is 0 exactly when `ok`; a successful report observed the checker
    /// the inventory pins (executable and import closure), has one passing result per inventory
    /// job and pair, in inventory order, with no omission, and every job that compiled was
    /// compiled by the pinned compiler (commit and binary digest) from a closure equal to the
    /// job's pin when it has one; and every control was refused. Returns every inconsistency.
    pub fn check_against(&self, inventory: &BindingInventory) -> Result<(), Vec<String>> {
        let mut why = Vec::new();
        if (self.exit == 0) != self.ok {
            why.push(format!("exit {} disagrees with ok {}", self.exit, self.ok));
        }
        if self.bases != inventory.bases {
            why.push("the bases are not the inventory's".into());
        }
        if self.allowed_patches != inventory.allowed_patches {
            why.push("the allowed patches are not the inventory's".into());
        }
        if self.ok {
            match &self.checker {
                None => why.push("a successful report observed no checker".into()),
                Some(c) => {
                    if c.executable_sha256 != inventory.checker.executable_sha256 {
                        why.push("the checker executable is not the pinned one".into());
                    }
                    if c.imports_sha256 != inventory.checker.imports_sha256 {
                        why.push("the checker's imports are not the pinned ones".into());
                    }
                }
            }
            let jobs: Vec<&str> = self.jobs.iter().map(|j| j.job.as_str()).collect();
            let want: Vec<&str> = inventory.jobs.iter().map(|j| j.id.as_str()).collect();
            if jobs != want {
                why.push("the job results are not the inventory's jobs in order".into());
            }
            let pairs: Vec<&str> = self.pairs.iter().map(|p| p.pair.as_str()).collect();
            let want: Vec<&str> = inventory.pairs.iter().map(|p| p.id.as_str()).collect();
            if pairs != want {
                why.push("the pair results are not the inventory's pairs in order".into());
            }
            for (r, job) in self.jobs.iter().zip(&inventory.jobs) {
                if r.outcome != Outcome::Pass {
                    why.push(format!("job {} did not pass", r.job));
                }
                match (job.expect, &r.chain) {
                    (Expect::Compiles, None) => {
                        why.push(format!("job {} compiled with no provenance chain", r.job));
                    }
                    (Expect::Compiles, Some(c)) => {
                        if r.exit != 0 {
                            why.push(format!("job {} exited {}", r.job, r.exit));
                        }
                        if c.compiler_commit != inventory.compiler.commit
                            || c.compiler_sha256 != inventory.compiler.binary_sha256
                        {
                            why.push(format!("job {} ran another compiler", r.job));
                        }
                        if let Some(pin) = job.source_closure_sha256
                            && c.source_closure_sha256 != Some(pin)
                        {
                            why.push(format!("job {} read another source closure", r.job));
                        }
                    }
                    (Expect::Fails, chain) => {
                        if chain.is_some() || r.exit == 0 {
                            why.push(format!("job {} must fail but compiled", r.job));
                        }
                        if !r.leftovers.is_empty() {
                            why.push(format!("job {} left bindable files", r.job));
                        }
                    }
                }
            }
            for p in &self.pairs {
                if p.outcome != Outcome::Pass || !p.fresh_imports {
                    why.push(format!("pair {} did not pass with fresh imports", p.pair));
                }
            }
            for c in &self.controls {
                if !c.refused {
                    why.push(format!("control {} was not refused", c.control));
                }
            }
        }
        if why.is_empty() { Ok(()) } else { Err(why) }
    }
}
