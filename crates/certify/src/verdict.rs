//! The driver's last line and exit status.
//!
//! Every run ends with one line that says what it showed, and an exit status that says the same
//! to a script: `0` when what was asked holds (or was checked, for a stage run, or prepared, for
//! `--prepare-only`), `1` when it was refused, `2` when a strict tier was not reached (or a
//! lifecycle's composed theorem does not build), `3` when the source is outside the subset, `4`
//! when the kernel does not support the lifecycle. [`Outcome`] holds what each kind of line needs;
//! [`line()`] formats it and [`verdict`] wraps it in the schema's [`Verdict`] with the run's names.

use solar_certify_schema::run::{Blocked, Status, Verdict};
use std::fmt::Write as _;

/// The order in which blocking features are listed; any other feature comes after them, in the
/// order it was first found.
pub const BLOCKED_ORDER: &[&str] = &[
    "external call",
    "contract creation",
    "inline assembly",
    "value transfer",
    "loop",
    "recursion",
    "bytecode",
];

/// One place where the source leaves the subset, as a check finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    /// The feature (`recursion`, `external call`...).
    pub feature: String,
    /// Where it is (`line 5`), or empty.
    pub location: String,
    /// What it is there.
    pub detail: String,
}

impl Reason {
    /// A reason.
    pub fn new(
        feature: impl Into<String>,
        location: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self { feature: feature.into(), location: location.into(), detail: detail.into() }
    }
}

/// Groups reasons by feature, in [`BLOCKED_ORDER`], each with its count and its first place.
pub fn group(reasons: &[Reason]) -> Vec<Blocked> {
    let mut groups: Vec<Blocked> = Vec::new();
    for r in reasons {
        match groups.iter_mut().find(|b| b.feature == r.feature) {
            Some(b) => b.count += 1,
            None => groups.push(Blocked {
                feature: r.feature.clone(),
                count: 1,
                first: r.location.clone(),
                detail: r.detail.clone(),
            }),
        }
    }
    let rank = |f: &str| BLOCKED_ORDER.iter().position(|o| *o == f).unwrap_or(BLOCKED_ORDER.len());
    groups.sort_by_key(|b| rank(&b.feature));
    groups
}

/// The text after `BLOCKED: `: `feature (Nx, first where: detail)` for each feature, joined by
/// `; `.
pub fn blocked_text(blocked: &[Blocked]) -> String {
    let mut s = String::new();
    for (i, b) in blocked.iter().enumerate() {
        if i > 0 {
            s.push_str("; ");
        }
        let at = if b.first.is_empty() { String::new() } else { format!("{}: ", b.first) };
        let _ = write!(s, "{} ({}x, first {at}{})", b.feature, b.count, b.detail);
    }
    s
}

/// The first `n` characters of `s`, as the lines that clip a message clip it.
pub fn clip(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// What a run of the stage proofs shows when it reaches no published certification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// A published statement was checked, but some of its parts are not proved.
    Published {
        /// The published theorem.
        theorem: String,
        /// The parts not proved, of `equivalence`, `termination`, `spec`, `resources`.
        missing: Vec<String>,
    },
    /// The bytecode's spec is proved by end-to-end theorems, the rest is not.
    Spec {
        /// The end-to-end theorems.
        theorems: Vec<String>,
    },
    /// Only the stages were checked: first lowered MIR to `last`.
    NotEndToEnd {
        /// The final EVM IR stage.
        last: String,
        /// The assembly status; only the text before its first `:` is printed.
        assembly: String,
    },
}

/// What a run ended with: one variant per form of last line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A stage run whose published statement proves the strongest status.
    StageCertified {
        /// The run's name.
        name: String,
        /// The contract.
        contract: String,
        /// The published theorem.
        theorem: String,
        /// The runtime bytecode, in hex.
        bytecode: String,
    },
    /// A stage run that checked less than the strongest status.
    StageChecked {
        /// The run's name.
        name: String,
        /// The contract.
        contract: String,
        /// What it checked.
        checked: Checked,
        /// The runtime bytecode, in hex.
        bytecode: String,
    },
    /// The requested tier holds.
    Tier {
        /// The tier, in lowercase (`certified`, `compiled`...).
        tier: String,
        /// The run's name.
        name: String,
        /// The record's path.
        record: String,
    },
    /// A strict tier below the requested one was reached.
    BelowTier {
        /// The run's name.
        name: String,
        /// The tier reached (`compiled`, `none`...).
        reached: String,
        /// The tier requested.
        tier: String,
        /// The components that do not hold.
        missing: Vec<String>,
    },
    /// The bounded loop tier holds.
    LoopTier {
        /// The tier, in lowercase.
        tier: String,
        /// The run's name.
        name: String,
        /// The checked final theorem.
        theorem: String,
        /// Each loop function's iteration bound (`f: ∀ K ≤ 8, valid`); empty for literal limits.
        bounds: Vec<String>,
        /// The theorem's axioms.
        axioms: Vec<String>,
        /// Why unbounded iteration counts are not certified, when they are not.
        unbounded: Option<String>,
    },
    /// The source is outside the subset.
    Blocked(Vec<Blocked>),
    /// A check refused the run: the text after `REJECTED: `.
    Rejected(String),
    /// A NatSpec clause was decided false, then the run went on and ended as `then`.
    Refuted {
        /// The decided refutation.
        refuted: String,
        /// What the run ended with afterwards.
        then: Then,
    },
    /// The lifecycle tier holds.
    LifecycleCertified {
        /// The kernel's detail.
        detail: String,
        /// The note on runtime loops (starting with `; `), or empty.
        loops: String,
    },
    /// The lifecycle's composed theorem does not build.
    LifecycleBlocked {
        /// The build's error lines.
        errors: String,
    },
    /// A lifecycle the kernel does not support: the text after `kernel: `.
    Unsupported(String),
    /// The inputs were prepared and no proof ran.
    Prepared {
        /// The Lean checkout.
        lean_dir: String,
        /// The inputs commit.
        inputs: String,
    },
    /// A translation request, with no assertion about a proof or a Lean checkout.
    Staged {
        /// The staged request's path.
        request: String,
        /// SHA-256 of those exact bytes.
        digest: String,
    },
    /// A replay gave the recorded outputs.
    Replayed {
        /// The fresh run's status (`CERTIFIED`, `COMPILED`...).
        status: String,
        /// The replayed directory.
        dir: String,
        /// The fresh run's record.
        fresh: String,
    },
    /// A replay whose fresh run did not succeed.
    ReplayFailed {
        /// The fresh run's status.
        status: String,
        /// The fresh run's exit status.
        exit: i32,
    },
}

/// What a run refuted by a NatSpec decision ended with afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    /// The build checked and refuted no declaration.
    NoKernelRefutation,
    /// It was blocked.
    Blocked(Vec<Blocked>),
    /// A check refused it.
    Failed(String),
    /// The driver failed.
    DriverFailed(String),
}

impl Outcome {
    /// The status the record and verdict carry.
    pub fn status(&self) -> Status {
        match self {
            Self::StageCertified { .. } | Self::LifecycleCertified { .. } => Status::Certified,
            Self::StageChecked { .. } => Status::Checked,
            Self::Tier { tier, .. } | Self::LoopTier { tier, .. } => tier_status(tier),
            Self::Replayed { status, .. } => tier_status(&status.to_lowercase()),
            Self::Blocked(_) | Self::LifecycleBlocked { .. } => Status::Blocked,
            Self::Unsupported(_) => Status::Unsupported,
            Self::Prepared { .. } | Self::Staged { .. } => Status::Prepared,
            Self::BelowTier { .. }
            | Self::Rejected(_)
            | Self::Refuted { .. }
            | Self::ReplayFailed { .. } => Status::Rejected,
        }
    }

    /// The tier the verdict names, for `TIER` and `CERTIFIED`.
    pub fn tier(&self) -> Option<String> {
        match self {
            Self::Tier { tier, .. } | Self::LoopTier { tier, .. } => Some(tier.clone()),
            Self::Replayed { status, .. } => Some(status.to_lowercase()),
            Self::StageCertified { .. } => Some("certified".into()),
            Self::LifecycleCertified { .. } => Some("lifecycle".into()),
            _ => None,
        }
    }

    /// What blocked the run.
    pub fn blocked(&self) -> Vec<Blocked> {
        match self {
            Self::Blocked(b) | Self::Refuted { then: Then::Blocked(b), .. } => b.clone(),
            _ => Vec::new(),
        }
    }

    /// The exit status.
    pub fn exit(&self) -> i32 {
        match self {
            Self::StageCertified { .. }
            | Self::StageChecked { .. }
            | Self::Tier { .. }
            | Self::LoopTier { .. }
            | Self::LifecycleCertified { .. }
            | Self::Replayed { .. }
            | Self::Prepared { .. }
            | Self::Staged { .. } => 0,
            Self::Rejected(_) | Self::Refuted { .. } => 1,
            Self::BelowTier { .. } | Self::LifecycleBlocked { .. } => 2,
            Self::Blocked(_) => 3,
            Self::Unsupported(_) => 4,
            Self::ReplayFailed { exit, .. } => *exit,
        }
    }

    /// The last line, without a newline.
    pub fn line(&self) -> String {
        match self {
            Self::StageCertified { name, contract, theorem, bytecode } => format!(
                "CERTIFIED {name} ({contract}): equivalence, termination, spec and resources by {theorem}; bytecode {bytecode}"
            ),
            Self::StageChecked { name, contract, checked, bytecode } => {
                let what = match checked {
                    Checked::Published { theorem, missing } => {
                        let missing =
                            if missing.is_empty() { "none".into() } else { missing.join(", ") };
                        format!("published {theorem}; not certified: not proved: {missing}")
                    }
                    Checked::Spec { theorems } => format!(
                        "spec of the bytecode by {}; not certified: equivalence, termination and resources not proved",
                        theorems.join(" ")
                    ),
                    Checked::NotEndToEnd { last, assembly } => {
                        let assembly = assembly.split(':').next().unwrap_or_default();
                        format!(
                            "not end to end: {last} (first lowered MIR to final EVM IR), assembly {assembly}"
                        )
                    }
                };
                format!("CHECKED {name} ({contract}), {what}; bytecode {bytecode}")
            }
            Self::Tier { tier, name, record } => {
                format!(
                    "{}: {name}: the requested tier holds (record {record})",
                    tier.to_uppercase()
                )
            }
            Self::BelowTier { name, reached, tier, missing } => format!(
                "REJECTED: strict tier: {name} reached {reached}, below the requested tier {tier} (false: {})",
                missing.join(", ")
            ),
            Self::LoopTier { tier, name, theorem, bounds, axioms, unbounded } => {
                let bounds =
                    if bounds.is_empty() { "literal limits".into() } else { bounds.join(", ") };
                let mut s = format!(
                    "{}: {name}: bounded loop tier: {theorem} checked ({bounds}; fresh bytes; axioms {})",
                    tier.to_uppercase(),
                    axioms.join(", ")
                );
                if let Some(why) = unbounded {
                    let _ = write!(s, "; unbounded n: not certified ({})", clip(why, 300));
                }
                s
            }
            Self::Blocked(b) => format!("BLOCKED: {}", blocked_text(b)),
            Self::Rejected(why) => format!("REJECTED: {why}"),
            Self::Refuted { refuted, then } => match then {
                Then::NoKernelRefutation => {
                    format!("REJECTED: {refuted} (decided; the kernel refuted no declaration)")
                }
                Then::Blocked(b) => {
                    format!("REJECTED: {refuted} (decided; then BLOCKED: {})", blocked_text(b))
                }
                Then::Failed(f) => format!("REJECTED: {refuted} (decided; then: {f})"),
                Then::DriverFailed(e) => {
                    format!("REJECTED: {refuted} (decided; then the driver failed: {e})")
                }
            },
            Self::LifecycleCertified { detail, loops } => {
                format!("CERTIFIED: lifecycle: {detail}{loops}")
            }
            Self::LifecycleBlocked { errors } => {
                format!("BLOCKED: lifecycle: the composed theorem does not build: {errors}")
            }
            Self::Unsupported(detail) => format!("UNSUPPORTED-lifecycle: kernel: {detail}"),
            Self::Prepared { lean_dir, inputs } => {
                format!("PREPARED: {lean_dir} at {inputs} (no proof run)")
            }
            Self::Staged { request, digest } => {
                format!(
                    "PREPARED: {request} sha256 {digest} (translation inputs only; no proof run)"
                )
            }
            Self::Replayed { status, dir, fresh } => format!(
                "{status}: replay of {dir}: a fresh cold run from the same pinned source/build inputs gave identical checked outputs ({fresh})"
            ),
            Self::ReplayFailed { status, exit } => {
                format!("REJECTED: replay: the fresh run's verdict is {status} (exit {exit})")
            }
        }
    }
}

/// The status of a run whose tier `tier` holds.
fn tier_status(tier: &str) -> Status {
    if tier == "certified" { Status::Certified } else { Status::Tier }
}

/// The last line and the exit status of an outcome.
pub fn line(outcome: &Outcome) -> (String, i32) {
    (outcome.line(), outcome.exit())
}

/// The run's names that a verdict carries beside its outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    /// The run's name.
    pub name: String,
    /// The contract.
    pub contract: Option<String>,
    /// The published theorem.
    pub theorem: Option<String>,
    /// Its statement.
    pub statement: Option<String>,
    /// The record's path.
    pub record: Option<String>,
}

/// The schema's verdict of an outcome, with the statement's whitespace collapsed.
pub fn verdict(outcome: &Outcome, names: &Names) -> Verdict {
    let (line, exit) = line(outcome);
    Verdict {
        status: outcome.status(),
        tier: outcome.tier(),
        name: names.name.clone(),
        contract: names.contract.clone(),
        theorem: names.theorem.clone(),
        statement: names
            .statement
            .as_deref()
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")),
        blocked: outcome.blocked(),
        record: names.record.clone(),
        line,
        exit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};

    fn show(o: &Outcome) -> String {
        let (line, exit) = line(o);
        format!("{exit} {line}")
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn stage_certified() {
        let o = Outcome::StageCertified {
            name: "storage".into(),
            contract: "Storage".into(),
            theorem: "Certified.storage.Final.final".into(),
            bytecode: "6080604052".into(),
        };
        assert_data_eq!(
            show(&o),
            str![
                "0 CERTIFIED storage (Storage): equivalence, termination, spec and resources by Certified.storage.Final.final; bytecode 6080604052"
            ]
        );
    }

    #[test]
    fn stage_checked() {
        let checked = |checked| {
            show(&Outcome::StageChecked {
                name: "counter".into(),
                contract: "Counter".into(),
                checked,
                bytecode: "6080".into(),
            })
        };
        assert_data_eq!(
            checked(Checked::Published {
                theorem: "Certified.counter.Final.final".into(),
                missing: strs(&["spec", "resources"]),
            }),
            str![
                "0 CHECKED counter (Counter), published Certified.counter.Final.final; not certified: not proved: spec, resources; bytecode 6080"
            ]
        );
        assert_data_eq!(
            checked(Checked::Published { theorem: "T".into(), missing: vec![] }),
            str![
                "0 CHECKED counter (Counter), published T; not certified: not proved: none; bytecode 6080"
            ]
        );
        assert_data_eq!(
            checked(Checked::Spec { theorems: strs(&["A.e2e_inc", "A.e2e_get"]) }),
            str![
                "0 CHECKED counter (Counter), spec of the bytecode by A.e2e_inc A.e2e_get; not certified: equivalence, termination and resources not proved; bytecode 6080"
            ]
        );
        assert_data_eq!(
            checked(Checked::NotEndToEnd {
                last: "Evm3".into(),
                assembly: "proved: walk of the bytecode".into(),
            }),
            str![
                "0 CHECKED counter (Counter), not end to end: Evm3 (first lowered MIR to final EVM IR), assembly proved; bytecode 6080"
            ]
        );
    }

    #[test]
    fn tier() {
        let o = Outcome::Tier {
            tier: "certified".into(),
            name: "entry_f4f02513".into(),
            record: "runs/spec-rec/record.json".into(),
        };
        assert_data_eq!(
            show(&o),
            str![
                "0 CERTIFIED: entry_f4f02513: the requested tier holds (record runs/spec-rec/record.json)"
            ]
        );
        assert_eq!(o.status(), Status::Certified);
        let o = Outcome::Tier { tier: "compiled".into(), name: "m".into(), record: "r".into() };
        assert_data_eq!(show(&o), str!["0 COMPILED: m: the requested tier holds (record r)"]);
        assert_eq!(o.status(), Status::Tier);
    }

    #[test]
    fn below_tier() {
        let o = Outcome::BelowTier {
            name: "m".into(),
            reached: "compiled".into(),
            tier: "certified".into(),
            missing: strs(&["spec", "strongest"]),
        };
        assert_data_eq!(
            show(&o),
            str![
                "2 REJECTED: strict tier: m reached compiled, below the requested tier certified (false: spec, strongest)"
            ]
        );
    }

    #[test]
    fn loop_tier() {
        let o = Outcome::LoopTier {
            tier: "certified".into(),
            name: "sum".into(),
            theorem: "Certified.sum.Final.final".into(),
            bounds: strs(&["Sum.sum: ∀ K ≤ 8, n ≤ K"]),
            axioms: strs(&["propext", "Classical.choice", "Quot.sound"]),
            unbounded: Some("the limit is a parameter".into()),
        };
        assert_data_eq!(
            show(&o),
            str![
                "0 CERTIFIED: sum: bounded loop tier: Certified.sum.Final.final checked (Sum.sum: ∀ K ≤ 8, n ≤ K; fresh bytes; axioms propext, Classical.choice, Quot.sound); unbounded n: not certified (the limit is a parameter)"
            ]
        );
        let o = Outcome::LoopTier {
            tier: "compiled".into(),
            name: "sum".into(),
            theorem: "F".into(),
            bounds: vec![],
            axioms: strs(&["propext"]),
            unbounded: None,
        };
        assert_data_eq!(
            show(&o),
            str![
                "0 COMPILED: sum: bounded loop tier: F checked (literal limits; fresh bytes; axioms propext)"
            ]
        );
    }

    #[test]
    fn blocked() {
        let reasons = [
            Reason::new(
                "recursion",
                "line 5",
                "unsupported: decrement can call itself (no @custom:decreases measure)",
            ),
            Reason::new("environment", "", "block.timestamp"),
            Reason::new("external call", "function f", "a.call()"),
            Reason::new("recursion", "line 9", "again"),
        ];
        let o = Outcome::Blocked(group(&reasons));
        assert_data_eq!(
            show(&o),
            str![
                "3 BLOCKED: external call (1x, first function f: a.call()); recursion (2x, first line 5: unsupported: decrement can call itself (no @custom:decreases measure)); environment (1x, first block.timestamp)"
            ]
        );
        assert_eq!(o.blocked().len(), 3);
        assert_eq!(o.status(), Status::Blocked);
    }

    #[test]
    fn rejected() {
        assert_data_eq!(
            show(&Outcome::Rejected(
                "replay: certify.log differs from the record (stale or edited run file)".into()
            )),
            str![
                "1 REJECTED: replay: certify.log differs from the record (stale or edited run file)"
            ]
        );
        assert_data_eq!(
            show(&Outcome::Rejected("lifecycle: storage: slot 0 is 0x1, not 0x2".into())),
            str!["1 REJECTED: lifecycle: storage: slot 0 is 0x1, not 0x2"]
        );
    }

    #[test]
    fn refuted() {
        let r = |then| {
            show(&Outcome::Refuted { refuted: "natspec: f: ensures x == 2 is false".into(), then })
        };
        assert_data_eq!(
            r(Then::NoKernelRefutation),
            str![
                "1 REJECTED: natspec: f: ensures x == 2 is false (decided; the kernel refuted no declaration)"
            ]
        );
        assert_data_eq!(
            r(Then::Blocked(group(&[Reason::new("loop", "", "a while loop")]))),
            str![
                "1 REJECTED: natspec: f: ensures x == 2 is false (decided; then BLOCKED: loop (1x, first a while loop))"
            ]
        );
        assert_data_eq!(
            r(Then::Failed("spec: g".into())),
            str!["1 REJECTED: natspec: f: ensures x == 2 is false (decided; then: spec: g)"]
        );
        assert_data_eq!(
            r(Then::DriverFailed("OSError: gone".into())),
            str![
                "1 REJECTED: natspec: f: ensures x == 2 is false (decided; then the driver failed: OSError: gone)"
            ]
        );
    }

    #[test]
    fn lifecycle() {
        assert_data_eq!(
            show(&Outcome::LifecycleCertified {
                detail: "the creation runs to the runtime".into(),
                loops: String::new()
            }),
            str!["0 CERTIFIED: lifecycle: the creation runs to the runtime"]
        );
        assert_data_eq!(
            show(&Outcome::LifecycleBlocked { errors: "error: unknown constant".into() }),
            str![
                "2 BLOCKED: lifecycle: the composed theorem does not build: error: unknown constant"
            ]
        );
        assert_data_eq!(
            show(&Outcome::Unsupported("a revert path: the creation with these arguments reaches REVERT at 12, outside the generic creation frame; nothing is built".into())),
            str!["4 UNSUPPORTED-lifecycle: kernel: a revert path: the creation with these arguments reaches REVERT at 12, outside the generic creation frame; nothing is built"]
        );
    }

    #[test]
    fn prepared() {
        assert_data_eq!(
            show(&Outcome::Prepared {
                lean_dir: "/w/solidity-lean".into(),
                inputs: "abc123".into()
            }),
            str!["0 PREPARED: /w/solidity-lean at abc123 (no proof run)"]
        );
        let staged = Outcome::Staged { request: "/r/request.json".into(), digest: "abc".into() };
        assert_eq!(staged.status(), Status::Prepared);
        assert_data_eq!(
            show(&staged),
            str!["0 PREPARED: /r/request.json sha256 abc (translation inputs only; no proof run)"]
        );
    }

    #[test]
    fn replay() {
        assert_data_eq!(
            show(&Outcome::Replayed {
                status: "CERTIFIED".into(),
                dir: "/r".into(),
                fresh: "/f/record.json".into()
            }),
            str![
                "0 CERTIFIED: replay of /r: a fresh cold run from the same pinned source/build inputs gave identical checked outputs (/f/record.json)"
            ]
        );
        assert_data_eq!(
            show(&Outcome::ReplayFailed { status: "BLOCKED".into(), exit: 3 }),
            str!["3 REJECTED: replay: the fresh run's verdict is BLOCKED (exit 3)"]
        );
    }

    #[test]
    fn full_verdict() {
        let o =
            Outcome::Tier { tier: "certified".into(), name: "e".into(), record: "r.json".into() };
        let names = Names {
            name: "e".into(),
            contract: Some("C".into()),
            theorem: Some("T".into()),
            statement: Some("∀ s,\n   P s".into()),
            record: Some("r.json".into()),
        };
        let v = verdict(&o, &names);
        assert_eq!(v.status, Status::Certified);
        assert_eq!(v.tier.as_deref(), Some("certified"));
        assert_eq!(v.statement.as_deref(), Some("∀ s, P s"));
        assert_eq!(v.exit, 0);
        assert_data_eq!(v.line, str!["CERTIFIED: e: the requested tier holds (record r.json)"]);
    }

    #[test]
    fn clips_characters() {
        assert_eq!(clip("∀∀∀", 2), "∀∀");
        assert_eq!(clip("ab", 5), "ab");
    }
}
