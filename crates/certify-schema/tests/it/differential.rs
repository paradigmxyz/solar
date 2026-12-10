//! The source differential's report: the harness's reports read back, and what the reader
//! refuses of them. Every edited report starts from one the harness wrote (`tests/harness/`).

use super::{differential_sweep, envelope, examples};
use alloy_primitives::{hex, keccak256};
use solar_certify_schema::{
    Document, Envelope, Kind, ReadError, VERSION,
    differential::{
        ConstructStatus, Deployed, DivergenceKind, Report, Reverted, SourceDifferential, Stopped,
        StoppedVerdict, Verdict,
    },
    readable_versions,
};

fn body(document: Document) -> String {
    let Document::SourceDifferential(d) = document else { unreachable!() };
    serde_json::to_string(&d).unwrap()
}

/// `body`, read as a `source_differential` at the current version.
fn read(body: &str) -> Result<Envelope, ReadError> {
    Envelope::from_json(&envelope(&VERSION.to_string(), "source_differential", body))
}

/// Asserts that `body` is refused, saying `why`.
fn refused(body: &str, why: &str) {
    let e = read(body).unwrap_err();
    assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(why), "{why}: {e}");
}

/// The harness's report `name`.
fn harness(name: &str) -> Document {
    let report = differential_sweep::report(name);
    differential_sweep::decode(&report).unwrap_or_else(|e| panic!("{name}: {e}")).into()
}

/// `log` without its lines starting with `prefix`.
fn without_lines(log: &str, prefix: &str) -> String {
    log.split('\n').filter(|l| !l.starts_with(prefix)).collect::<Vec<_>>().join("\n")
}

/// A check that agreed, one whose deployment alone diverges and one the front end stopped read
/// back as the shapes they are.
#[test]
fn source_differential_examples_read_as_their_shapes() {
    let shapes = [
        (examples::example(Kind::SourceDifferential), Verdict::Agree, true),
        (examples::diverging_differential(), Verdict::Diverge, true),
        (examples::stopped_differential(), Verdict::Incomplete, false),
    ];
    for (document, verdict, ran) in shapes {
        let Document::SourceDifferential(d) = read(&body(document.clone())).unwrap().document
        else {
            panic!("not a source_differential")
        };
        assert_eq!(d.verdict(), verdict);
        assert_eq!(matches!(d, SourceDifferential::Ran(_)), ran);
        assert_eq!(Document::from(d), document);
    }
    let Document::SourceDifferential(SourceDifferential::Ran(r)) =
        examples::diverging_differential()
    else {
        unreachable!()
    };
    assert!(r.divergences.is_empty() && !r.deployment.divergences.is_empty());
}

/// Either shape is read strictly: an unknown or a missing field, a key twice, a verdict,
/// pipeline or divergence kind outside its closed set, and a struct written as an array are
/// refused.
#[test]
fn source_differential_refuses_what_it_does_not_write() {
    let ran = body(examples::example(Kind::SourceDifferential));
    let stopped = body(examples::stopped_differential());
    refused(&ran.replacen('{', r#"{"extra":1,"#, 1), "unknown field `extra`");
    refused(&ran.replacen(r#""fuel":100000,"#, "", 1), "missing field `fuel`");
    refused(&ran.replacen('{', r#"{"fuel":1,"#, 1), "duplicate key `fuel`");
    refused(
        &ran.replacen(r#""verdict":"agree""#, r#""verdict":"agreed""#, 1),
        "unknown variant `agreed`",
    );
    refused(
        &ran.replacen(r#""solc_pipeline":"legacy""#, r#""solc_pipeline":"via_ir""#, 1),
        "unknown variant `via_ir`",
    );
    let diverge = body(examples::diverging_differential());
    refused(&diverge.replacen("solc-vs-solidcore", "solc-vs-solc", 1), "solc-vs-solc");
    refused(
        &diverge.replacen(r#""solar":[]"#, r#""solar":"aborted""#, 1),
        "did not match any variant",
    );
    // A check that stopped always writes `functions`, `null` when it has none.
    let Document::SourceDifferential(SourceDifferential::Stopped(s)) =
        examples::stopped_differential()
    else {
        unreachable!()
    };
    let without = Stopped { verdict: StoppedVerdict::Error, functions: None, ..s };
    let text = serde_json::to_string(&without).unwrap();
    assert!(text.contains(r#""functions":null"#), "{text}");
    read(&text).unwrap();
    refused(&text.replacen(r#","functions":null"#, "", 1), "missing field `functions`");
    refused(
        &stopped.replacen(r#""verdict":"incomplete""#, r#""verdict":"stopped""#, 1),
        "unknown variant `stopped`",
    );
    refused(r#"["Vault","Vault.sol","error","no",null]"#, "neither the report of a check that ran");
}

/// A deployment's arguments are `0x` and lowercase hex of whole bytes, `"0x"` when there are
/// none: without the prefix, with an odd digit, uppercase or another character, they are refused.
#[test]
fn source_differential_refuses_unprefixed_arguments() {
    let ran = body(examples::example(Kind::SourceDifferential));
    assert!(ran.contains(r#""args":"0x""#), "{ran}");
    let diverge = body(examples::diverging_differential());
    let args = format!("{:064x}{:064x}", 1, 0);
    assert!(diverge.contains(&format!(r#""args":"0x{args}""#)), "{diverge}");
    for bad in ["", "0x7", "0X07", "0x0A", "07", "0xzz"] {
        refused(
            &ran.replacen(r#""args":"0x""#, &format!(r#""args":"{bad}""#), 1),
            "are not 0x and lowercase hex of whole bytes",
        );
    }
    refused(
        &diverge.replacen(&format!(r#""args":"0x{args}""#), &format!(r#""args":"{args}""#), 1),
        "deployment run 1's args",
    );
}

/// The kind is new at 2.4: no earlier version reads it.
#[test]
fn source_differential_reads_only_at_its_version() {
    let versions: Vec<_> = readable_versions(Kind::SourceDifferential).collect();
    let earlier = ["2.6", "2.5", "2.4"].map(|v| v.parse().unwrap());
    assert_eq!(versions, [&[VERSION][..], &earlier].concat());
}

/// The committed stopped example, its verdict replaced by `verdict`.
fn stopped_fixture_with(verdict: &str) -> String {
    let text =
        String::from_utf8(super::read("tests/fixtures/source_differential_stopped.json")).unwrap();
    let edited =
        text.replacen(r#""verdict": "incomplete""#, &format!(r#""verdict": "{verdict}""#), 1);
    assert_ne!(edited, text);
    edited
}

/// A check that stopped compared nothing: its verdict is `incomplete` or `error`. The committed
/// example with `agree` or `diverge` instead is refused; with `error` and no functions it reads.
#[test]
fn stopped_differential_neither_agrees_nor_diverges() {
    for verdict in ["agree", "diverge"] {
        let e = Envelope::from_json(&stopped_fixture_with(verdict)).unwrap_err();
        assert!(
            matches!(e, ReadError::Json(_))
                && e.to_string().contains(&format!("unknown variant `{verdict}`")),
            "{verdict}: {e}"
        );
    }
    let functions = "[\n      \"get()\"\n    ]";
    let error = stopped_fixture_with("error");
    assert!(error.contains(functions), "{error}");
    let read = Envelope::from_json(&error.replacen(functions, "null", 1)).unwrap();
    let Document::SourceDifferential(d) = read.document else { unreachable!() };
    assert_eq!(d.verdict(), Verdict::Error);
}

/// The published schema allows a stopped check only `incomplete` and `error`.
#[test]
fn stopped_differential_schema_allows_no_agreement() {
    let schema: serde_json::Value =
        serde_json::from_str(&solar_certify_schema::json_schema_text()).unwrap();
    let defs = &schema["$defs"];
    let mut verdict = &defs["Stopped"]["properties"]["verdict"];
    if let Some(r) = verdict["$ref"].as_str() {
        verdict = &defs[r.strip_prefix("#/$defs/").unwrap()];
    }
    let mut allowed: Vec<&str> = verdict["enum"]
        .as_array()
        .or_else(|| verdict["oneOf"].as_array())
        .unwrap_or_else(|| panic!("{verdict}"))
        .iter()
        .map(|v| v.as_str().or_else(|| v["const"].as_str()).unwrap_or_else(|| panic!("{v}")))
        .collect();
    allowed.sort();
    assert_eq!(allowed, ["error", "incomplete"]);
}

/// A check that ran concludes what its divergences and counts show: the agreeing and the
/// diverging examples with any other verdict are refused.
#[test]
fn ran_differential_verdict_is_what_it_shows() {
    let ran = body(examples::example(Kind::SourceDifferential));
    for other in ["diverge", "incomplete", "error"] {
        refused(
            &ran.replacen(r#""verdict":"agree""#, &format!(r#""verdict":"{other}""#), 1),
            "a check that ran whose verdict is",
        );
    }
    let diverge = body(examples::diverging_differential());
    for other in ["agree", "incomplete", "error"] {
        refused(
            &diverge.replacen(r#""verdict":"diverge""#, &format!(r#""verdict":"{other}""#), 1),
            "a check that ran whose verdict is",
        );
    }
}

/// The report of `document`, a check that ran, edited by `edit`, as a body.
fn ran_edited(document: Document, edit: impl FnOnce(&mut Report)) -> String {
    let Document::SourceDifferential(SourceDifferential::Ran(mut r)) = document else {
        unreachable!()
    };
    edit(&mut r);
    serde_json::to_string(&SourceDifferential::Ran(r)).unwrap()
}

/// Call data of `function` on `words` zero words.
fn calldata(function: &str, words: usize) -> String {
    format!("0x{}{}", hex::encode(&keccak256(function)[..4]), "00".repeat(32 * words))
}

/// The harness's report of a Counter whose solar runtime subtracts where it should add (39
/// diverging calls, the first `inc(uint256)` at 9, rows 29 to 38 sequence calls), edited by
/// `edit`.
fn diverging_edited(edit: impl FnOnce(&mut Report)) -> String {
    ran_edited(harness("call_diverge"), edit)
}

/// Every report the harness wrote reads, and concludes the verdict it wrote.
#[test]
fn consistent_differentials_read() {
    for name in differential_sweep::REPORTS {
        let document = harness(name);
        let Document::SourceDifferential(d) = read(&body(document.clone())).unwrap().document
        else {
            unreachable!()
        };
        assert_eq!(Document::from(d), document, "{name}");
    }
}

/// The deployment's divergences are its runs': the diverging example with them cleared and
/// `agree` is refused, though its run still records solc-vs-solidcore.
#[test]
fn deployment_divergences_are_its_runs() {
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            r.deployment.divergences.clear();
            r.verdict = Verdict::Agree;
        }),
        "deployment divergences [] are not its runs'",
    );
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            r.deployment.divergences.push(DivergenceKind::SolcVsSolar);
        }),
        "are not its runs'",
    );
}

/// A run's divergences are what it shows: solc's and solar's deployments differing, and solc's
/// storage and SolidCore's construction (Lean's `DEPLOY` or `DEPLOYW` record) differing.
#[test]
fn deployment_runs_show_their_divergences() {
    let agree = || examples::example(Kind::SourceDifferential);
    // The run's legs differ, but it records nothing.
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            r.deployment.runs[1].divergences.clear();
            r.deployment.divergences.clear();
            r.verdict = Verdict::Agree;
        }),
        "deployment run 1's divergences [] are not what it shows",
    );
    refused(
        &ran_edited(agree(), |r| {
            r.deployment.runs[0].solar = Deployed::Storage(vec!["0:1".into()])
        }),
        "deployment run 0's divergences [] are not what it shows",
    );
    // The legs agree, but it records a divergence.
    refused(
        &ran_edited(agree(), |r| {
            r.deployment.runs[0].divergences = vec![DivergenceKind::SolcVsSolar];
            r.deployment.divergences = vec![DivergenceKind::SolcVsSolar];
            r.verdict = Verdict::Diverge;
        }),
        "deployment run 0's divergences [SolcVsSolar] are not what it shows",
    );
    // Without constructor arguments, SolidCore's construction (and Lean's log) left other
    // storage.
    refused(
        &ran_edited(agree(), |r| {
            r.deployment.solidcore = Some(vec!["0:1".into()]);
            r.lean.log =
                r.lean.log.replacen("DEPLOY returned st=\n", "DEPLOY returned st=0:1\n", 1);
        }),
        "deployment run 0's divergences [] are not what it shows",
    );
    // A kind a deployment never has.
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            r.deployment.runs[1].divergences.push(DivergenceKind::SolidcoreNoResult);
            r.deployment.divergences.push(DivergenceKind::SolidcoreNoResult);
        }),
        "are not what it shows",
    );
    // SolidCore's storage without its construction returning.
    refused(
        &ran_edited(agree(), |r| r.deployment.solidcore_status = ConstructStatus::Failed),
        "SolidCore's construction is Failed but",
    );
}

/// What Lean's log shows of SolidCore's constructions is the report's: an agreeing report whose
/// log says the construction failed (`DEPLOY failed`) is refused, as is one whose log the
/// harness's reader refuses (a construction missing, or on other words), or whose construction
/// on a run's words no longer gives that run's recorded kinds.
#[test]
fn deployments_are_what_lean_shows() {
    let agree = || examples::example(Kind::SourceDifferential);
    refused(
        &ran_edited(agree(), |r| r.lean.log = "DEPLOY failed\nEND".into()),
        "is not the one Lean's log shows",
    );
    refused(
        &ran_edited(agree(), |r| {
            r.lean.log = r.lean.log.replacen("DEPLOY returned st=\n", "DEPLOY returned st=0:1\n", 1)
        }),
        "is not the one Lean's log shows",
    );
    let diverge = examples::diverging_differential;
    refused(
        &ran_edited(diverge(), |r| r.lean.log = without_lines(&r.lean.log, "DEPLOYW 2,0 ")),
        "is not Lean's records as the harness reads them",
    );
    refused(
        &ran_edited(diverge(), |r| {
            r.lean.log = r.lean.log.replacen("DEPLOYW 2,0 ", "DEPLOYW 3,0 ", 1)
        }),
        "is not Lean's records as the harness reads them",
    );
    refused(
        &ran_edited(diverge(), |r| {
            r.lean.log = r.lean.log.replacen(
                "DEPLOYW 1,0 returned st=0:1,1:2",
                "DEPLOYW 1,0 returned st=0:1,1:1",
                1,
            )
        }),
        "deployment run 1's divergences [SolcVsSolidcore] are not what it shows",
    );
}

/// The call counts are the functions' rows: the agreeing example with 0 generated calls and 70
/// compared is refused, as is any other count the rows do not sum to.
#[test]
fn call_counts_are_the_functions() {
    let agree = || examples::example(Kind::SourceDifferential);
    refused(&ran_edited(agree(), |r| r.calls = 0), "calls 0 are not its functions' 70");
    refused(&ran_edited(agree(), |r| r.calls = 71), "calls 71 are not its functions' 70");
    refused(&ran_edited(agree(), |r| r.compared = 69), "compared 69 is not its functions' 70");
    refused(
        &ran_edited(agree(), |r| {
            r.calls = 71;
            r.functions[0].calls = 18;
        }),
        "compared 70 and skipped 0 and 0 are not its calls 71",
    );
    refused(
        &ran_edited(agree(), |r| {
            r.functions[0].calls = 16;
            r.calls = 69;
        }),
        "compares 17 of 16 calls",
    );
    refused(
        &ran_edited(agree(), |r| r.solc_resource_limited = 1),
        "solc_resource_limited 1 is not between 0 and 0",
    );
    refused(
        &ran_edited(agree(), |r| {
            r.compared = 69;
            r.functions[0].compared = 16;
            r.skipped_solc_resource_limit = 1;
        }),
        "solc_resource_limited 0 is not between 1 and 1",
    );
}

/// Each function is listed once, and one the generator builds no calls of has none.
#[test]
fn functions_hold_together() {
    let agree = || examples::example(Kind::SourceDifferential);
    refused(
        &ran_edited(agree(), |r| r.functions[0].uncovered = Some("a mapping".into())),
        "uncovered function get() has 17 calls",
    );
    refused(
        &ran_edited(agree(), |r| {
            let mut f = r.functions[0].clone();
            f.calls = 0;
            f.compared = 0;
            r.functions.push(f);
            r.incomplete_functions = vec!["get()".into()];
            r.verdict = Verdict::Incomplete;
        }),
        "function get() is listed twice",
    );
}

/// A diverging call's kinds are what its legs show, and it is a compared call of a function.
#[test]
fn diverging_calls_show_their_kinds() {
    refused(
        &diverging_edited(|r| r.divergences[0].kinds = vec![DivergenceKind::SolcVsSolar]),
        "divergence 0's kinds [SolcVsSolar] are not what its legs show",
    );
    refused(
        &diverging_edited(|r| r.divergences[0].solar = r.divergences[0].solc.clone()),
        "are not what its legs show",
    );
    refused(&diverging_edited(|r| r.divergences[0].kinds.clear()), "are not what its legs show");
    refused(
        &diverging_edited(|r| r.divergences[0].solar = "resource limit (OutOfGas(Basic))".into()),
        "divergence 0's solar leg \"resource limit (OutOfGas(Basic))\" is not one the harness \
         compares",
    );
    refused(
        &diverging_edited(|r| r.divergences[0].function = "nope()".into()),
        "calls nope(), which is no function",
    );
    refused(&diverging_edited(|r| r.divergences[0].index = 70), "divergence 0's index 70 is not");
    refused(
        &diverging_edited(|r| {
            let again = r.divergences[0].clone();
            r.divergences.push(again);
        }),
        "divergence 39's index 9 is not",
    );
    refused(
        &diverging_edited(|r| {
            r.functions[1].compared = 0;
            r.compared = 17;
            r.skipped_resource_limit = 53;
            r.incomplete_functions = vec!["inc(uint256)".into()];
        }),
        "diverging calls but 0 compared",
    );
}

/// A check that ran made a deployment solc's creation code returned on: the harness stops with
/// an error before generating any call otherwise. The diverging example without its deployments
/// (and their divergences, concluding agree), and either example with every solc deployment
/// reverted, are refused.
#[test]
fn ran_checks_deployed() {
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            r.deployment.runs.clear();
            r.deployment.divergences.clear();
            r.verdict = Verdict::Agree;
        }),
        "a check that ran has no deployment",
    );
    refused(
        &ran_edited(examples::example(Kind::SourceDifferential), |r| {
            r.deployment.runs[0].solc = Deployed::Reverted(Reverted::Reverted);
            r.deployment.runs[0].solar = Deployed::Reverted(Reverted::Reverted);
        }),
        "solc's deployment returned on no run",
    );
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            for run in &mut r.deployment.runs {
                run.solc = Deployed::Reverted(Reverted::Reverted);
                run.solar = Deployed::Reverted(Reverted::Reverted);
                run.divergences.clear();
            }
            r.deployment.divergences.clear();
            r.lean.log = without_lines(&r.lean.log, "DEPLOYW ");
            r.verdict = Verdict::Agree;
        }),
        "solc's deployment returned on no run",
    );
}

/// Two reverted deployments never diverge: each keeps the empty storage it started from, and the
/// harness compares only whether each returned and its storage.
#[test]
fn reverted_deployments_agree() {
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            let run = &mut r.deployment.runs[1];
            run.solc = Deployed::Reverted(Reverted::Reverted);
            run.solar = Deployed::Reverted(Reverted::Reverted);
            run.divergences = vec![DivergenceKind::SolcVsSolar];
            r.deployment.divergences = vec![DivergenceKind::SolcVsSolar];
            r.lean.log = without_lines(&r.lean.log, "DEPLOYW 1,0 ");
        }),
        "deployment run 1's divergences [SolcVsSolar] are not what it shows",
    );
}

/// The deployments are the generator's: one with `0x` for a constructor without arguments, else
/// the three lists the generator makes from the seed for some constructor of their words.
#[test]
fn deployments_are_the_generators() {
    let agree = || examples::example(Kind::SourceDifferential);
    let diverge = examples::diverging_differential;
    let lists = "are not the trials the generator makes from seed 1";
    refused(
        &ran_edited(agree(), |r| {
            let run = r.deployment.runs[0].clone();
            r.deployment.runs.push(run);
        }),
        "a constructor without arguments is deployed once, not 2 times",
    );
    refused(&ran_edited(diverge(), |r| r.deployment.runs.swap(0, 1)), lists);
    refused(&ran_edited(diverge(), |r| r.deployment.runs[1].args.push_str("00")), lists);
    refused(&ran_edited(diverge(), |r| r.deployment.runs[1].args = "0x".into()), lists);
    refused(
        &ran_edited(diverge(), |r| {
            let run = r.deployment.runs[0].clone();
            r.deployment.runs.extend([run.clone(), run]);
        }),
        lists,
    );
    // A lone all-zero list, or two: the generator always has three.
    for keep in [1, 2] {
        refused(
            &ran_edited(diverge(), |r| {
                r.deployment.runs.truncate(keep);
                r.deployment.divergences =
                    r.deployment.runs.iter().flat_map(|run| run.divergences.clone()).collect();
            }),
            lists,
        );
    }
    // The second list nonzero beyond its first word, or no parameter's value.
    for second in [format!("0x{:064x}{:064x}", 1, 1), format!("0x{:064x}{:064x}", 2, 0)] {
        refused(&ran_edited(diverge(), |r| r.deployment.runs[1].args = second), lists);
    }
    // A list twice.
    refused(&ran_edited(diverge(), |r| r.deployment.runs[2] = r.deployment.runs[1].clone()), lists);
}

/// Each deployment storage is rendered as the harness renders a map: words without leading
/// zeros, slots in increasing order, no zero values.
#[test]
fn deployment_storage_is_rendered_as_written() {
    let bad: [&[&str]; 7] = [
        &["0:07"],
        &["00:7"],
        &["0:7", "0:8"],
        &["1:7", "0:7"],
        &["0:7", "1:0"],
        &["0:A"],
        &["0x0:7"],
    ];
    for storage in bad {
        let storage: Vec<String> = storage.iter().map(|s| s.to_string()).collect();
        refused(
            &ran_edited(examples::diverging_differential(), |r| {
                r.deployment.runs[1].solc = Deployed::Storage(storage.clone())
            }),
            "deployment run 1's solc storage",
        );
        refused(
            &ran_edited(examples::example(Kind::SourceDifferential), |r| {
                r.deployment.solidcore = Some(storage)
            }),
            "SolidCore's construction storage",
        );
    }
}

/// Each function has the calls the generator makes of it from the seed.
#[test]
fn functions_have_the_generators_calls() {
    refused(
        &ran_edited(examples::example(Kind::SourceDifferential), |r| {
            (r.functions[0].calls, r.functions[0].compared) = (7, 7);
            (r.functions[1].calls, r.functions[1].compared) = (63, 63);
        }),
        "function get() has 7 calls, where the generator makes 5 single calls",
    );
    refused(
        &ran_edited(examples::example(Kind::SourceDifferential), |r| {
            (r.calls, r.compared) = (57, 57);
            (r.functions[0].calls, r.functions[0].compared) = (4, 4);
        }),
        "function get() has 4 calls, where the generator makes 5 to 54 of it on 1 deployments",
    );
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            (r.functions[0].calls, r.functions[0].compared) = (27, 27);
            (r.functions[1].calls, r.functions[1].compared) = (22, 22);
        }),
        "function a() has 27 calls, where the generator makes 15 single calls",
    );
}

/// A diverging call is the call the generator makes at its index: its call data, value and
/// starting storage, each storage slot once.
#[test]
fn diverging_calls_are_the_generators() {
    let generated = "the generator makes at";
    for edit in [
        (|r: &mut Report| r.divergences[0].call.calldata = calldata("inc(int256)", 1))
            as fn(&mut Report),
        |r| r.divergences[0].call.calldata.push_str("00"),
        |r| r.divergences[0].call.calldata = "0x".into(),
        |r| r.divergences[0].call.calldata.make_ascii_uppercase(),
        |r| r.divergences[0].call.value = "2".into(),
        |r| r.divergences[0].call.value = "1".into(),
        |r| r.divergences[29].call.value = "1".into(),
        |r| r.divergences[0].call.storage = vec!["0:1".into()],
    ] {
        refused(&diverging_edited(edit), generated);
    }
    refused(
        &diverging_edited(|r| r.divergences[0].call.storage = vec!["0:1".into(), "0:2".into()]),
        "storage slot 0 is set twice",
    );
    refused(
        &diverging_edited(|r| r.divergences[0].call.storage = vec!["0:01".into()]),
        "is not slot:value words",
    );
}

/// A diverging call's legs are rendered as the harness renders them, and are legs it compares:
/// an EVM leg always has a result, solar's never stopped on a resource limit, SolidCore's never
/// do, a failed leg kept the call's starting storage and logged nothing, and an EVM log has at
/// most four topics.
#[test]
fn diverging_call_legs_are_rendered_as_written() {
    for bad in [
        "returned out=0x0A logs=[] storage={}",
        "returned out=0x2 logs=[] storage={}",
        "returned out=0x02 logs=[] storage={1:1,0:1}",
        "returned out=0x02 logs=[] storage={0:0}",
        "returned out=0x02 logs=[] storage={0:01}",
        "returned  out=0x02 logs=[] storage={}",
        "returned out=0x02 logs=[] storage={} ",
        "returned out=0x02 logs=[;] storage={}",
        "returned out=0x02 logs=[1,2,3,4,5/] storage={}",
        "failed out=0x02 logs=[/] storage={}",
        "failed out=0x02 logs=[] storage={0:1}",
        "resource limit (out of gas)",
    ] {
        refused(
            &diverging_edited(|r| r.divergences[0].solar = bad.into()),
            &format!("divergence 0's solar leg {bad:?} is no leg"),
        );
    }
    for (leg, rendered) in [
        ("solar", solar_certify_schema::differential::NO_RESULT),
        ("solar", "resource limit (OutOfGas(Basic))"),
        ("solidcore", "resource limit (OutOfGas(Basic))"),
        ("solidcore_runtime", "resource limit (OutOfGas(Basic))"),
    ] {
        refused(
            &diverging_edited(|r| {
                let d = &mut r.divergences[0];
                *match leg {
                    "solar" => &mut d.solar,
                    "solidcore" => &mut d.solidcore,
                    _ => &mut d.solidcore_runtime,
                } = rendered.into();
            }),
            "is not one the harness compares",
        );
    }
    // Legs the harness can write read: a failed leg that kept the call's storage, a log of four
    // topics, and solc stopped on a resource limit.
    for edit in [
        (|r: &mut Report| {
            let d = r.divergences.iter_mut().find(|d| d.call.storage.len() > 1).unwrap();
            let kept: Vec<&str> =
                d.call.storage.iter().filter(|e| !e.ends_with(":0")).map(String::as_str).collect();
            d.solar = format!("failed out=0x logs=[] storage={{{}}}", kept.join(","));
            d.kinds = d.shown_kinds(true);
        }) as fn(&mut Report),
        |r| r.divergences[0].solar = "returned out=0x02 logs=[1,2,3,4/ff] storage={}".into(),
        |r| {
            r.divergences[0].solc = "resource limit (OutOfGas(Basic))".into();
            r.divergences[0].kinds = vec![DivergenceKind::SolarVsSolidcore];
            r.solc_resource_limited = 1;
        },
    ] {
        read(&diverging_edited(edit)).unwrap();
    }
}

/// Single calls come before sequences: a sequence call among the single calls, or a single call
/// among the sequences, is not the call the generator makes there.
#[test]
fn sequences_follow_single_calls() {
    refused(
        &diverging_edited(|r| r.divergences[0].function.push_str(" (sequence)")),
        "divergence 0 is the call inc(uint256) (sequence)",
    );
    refused(
        &diverging_edited(|r| r.divergences[30].function = "inc(uint256)".into()),
        "divergence 30 is the call inc(uint256) CallDoc",
    );
}

/// The digests are SHA-256 hex, and the Lean leg's resources are what the harness measures.
#[test]
fn resources_are_measured() {
    let agree = || examples::example(Kind::SourceDifferential);
    refused(
        &ran_edited(agree(), |r| r.solc_sha256 = "35".into()),
        "solc_sha256 \"35\" is not 64 lowercase hex digits",
    );
    refused(&ran_edited(agree(), |r| r.source_sha256.make_ascii_uppercase()), "source_sha256");
    refused(&ran_edited(agree(), |r| r.solar_runtime_sha256.push('0')), "solar_runtime_sha256");
    refused(&ran_edited(agree(), |r| r.lean.secs = -1.0), "wall time -1 is negative");
    for log in ["R 0 ok 1", "a\n\nb", "Maximum resident set size (kbytes): 1", &"a\n".repeat(13)] {
        let log = log.trim_end().to_string();
        refused(&ran_edited(agree(), |r| r.lean.log = log), "is not the harness's tail of it");
    }
}

/// A check that stopped is one of the harness's two stops: an error without functions, or the
/// front end's refusal with the functions it would have covered, each once.
#[test]
fn stopped_checks_are_the_harness_stops() {
    let Document::SourceDifferential(SourceDifferential::Stopped(s)) =
        examples::stopped_differential()
    else {
        unreachable!()
    };
    let text = |s: Stopped| serde_json::to_string(&s).unwrap();
    refused(
        &text(Stopped { functions: None, ..s.clone() }),
        "a check that stopped as Incomplete with functions None",
    );
    refused(
        &text(Stopped { verdict: StoppedVerdict::Error, ..s.clone() }),
        "a check that stopped as Error with functions Some",
    );
    refused(
        &text(Stopped { functions: Some(vec!["get()".into(), "get()".into()]), ..s.clone() }),
        "function get() is listed twice",
    );
    read(&text(Stopped { verdict: StoppedVerdict::Error, functions: None, ..s })).unwrap();
}

/// The harness's report of a constructor check whose second deployment diverges from
/// SolidCore's, without that deployment and its divergence and concluding agree, is refused: the
/// generator always tries a nonzero first word after the all-zero list.
#[test]
fn a_dropped_constructor_deployment_is_refused() {
    let dropped = ran_edited(harness("ctor_second_diverge"), |r| {
        r.deployment.runs.remove(1);
        r.deployment.divergences.clear();
        r.verdict = Verdict::Agree;
    });
    refused(&dropped, "are not the trials the generator makes from seed 1");
    // With Lean's record of it dropped too.
    let dropped = ran_edited(harness("ctor_second_diverge"), |r| {
        r.deployment.runs.remove(1);
        r.deployment.divergences.clear();
        r.lean.log = without_lines(&r.lean.log, "DEPLOYW 1,0 ");
        r.verdict = Verdict::Agree;
    });
    refused(&dropped, "are not the trials the generator makes from seed 1");
}

/// The harness's agreeing report with only its Lean log changed to a failed construction is
/// refused: the harness reads SolidCore's construction from that record.
#[test]
fn a_contradicting_lean_deployment_is_refused() {
    let failed = ran_edited(harness("agree"), |r| r.lean.log = "DEPLOY failed\nEND".into());
    refused(&failed, "is not the one Lean's log shows");
}

/// The harness's report of a constructor check whose second trial diverges, with that trial made
/// an agreeing `(0x2000, 0)` (its Lean record and the summary to match) and `(2, 0)` still third,
/// is refused: `0x2000` second is an `address` parameter's, whose third value is `0x1000`.
#[test]
fn an_address_trial_is_followed_by_the_callee() {
    let swapped = ran_edited(harness("ctor_second_diverge"), |r| {
        let run = &mut r.deployment.runs[1];
        run.args = format!("0x{:064x}{:064x}", 0x2000, 0);
        let st = vec!["0:2000".to_string(), "1:2000".to_string()];
        (run.solc, run.solar) = (Deployed::Storage(st.clone()), Deployed::Storage(st));
        run.divergences.clear();
        r.deployment.divergences.clear();
        r.lean.log = r.lean.log.replacen(
            "DEPLOYW 1,0 returned st=0:1,1:2",
            "DEPLOYW 2000,0 returned st=0:2000,1:2000",
            1,
        );
        r.verdict = Verdict::Agree;
    });
    refused(&swapped, "are not the trials the generator makes from seed 1");
}

/// The harness's report of a constructor check with only its first Lean record changed to
/// `DEPLOYW 0,0 none` is refused: its call 0 on that deployment shows a SolidCore result, which
/// the statement's source side does not give after a construction that gave none.
#[test]
fn a_failed_construction_gives_no_result() {
    let none = ran_edited(harness("ctor_deploy_diverge"), |r| {
        let line = r.lean.log.lines().find(|l| l.starts_with("DEPLOYW 0,0 ")).unwrap().to_string();
        r.lean.log = r.lean.log.replacen(&line, "DEPLOYW 0,0 none", 1);
    });
    refused(&none, "divergence 0's SolidCore leg");
}

/// The harness's agreeing report of a constructor check with one more generated call, counted as
/// stopped on solar's resource limit, is refused: three deployments make each function's single
/// calls a multiple of three, and a resource stop changes what was compared, not what was
/// generated.
#[test]
fn a_resource_stop_adds_no_call() {
    let more = ran_edited(harness("ctor_agree"), |r| {
        r.calls += 1;
        r.functions[0].calls += 1;
        r.skipped_resource_limit += 1;
    });
    refused(&more, "function a() has 26 calls, where the generator makes 15 single calls");
}

/// The harness's agreeing report with only a function's signature changed to one no compiler
/// writes is refused, never generated from: a width outside the ABI's, a numeral not written
/// canonically, a zero-length or empty type, and a static type of more words than the generator
/// builds, however large, are each refused before any call is built.
#[test]
fn a_malformed_signature_is_refused() {
    for signature in [
        "inc(bytes33)",
        "inc(bytes0)",
        "inc(int0)",
        "inc(uint7)",
        "inc(uint264)",
        "inc(uint08)",
        "inc(uint+8)",
        "inc(bytes33[])",
        "inc(uint256[0])",
        "inc(())",
        "inc(uint256[33])",
        "inc(uint256[4294967296])",
        "inc(uint256[18446744073709551615])",
        "inc(uint256[99999999999999999999])",
        "inc(uint8[4][4][4])",
        "inc((uint8,uint8)[17])",
        "inc(((((((((((uint8)))))))))))",
    ] {
        let edited = ran_edited(harness("agree"), |r| r.functions[1].signature = signature.into());
        refused(&edited, &format!("function {signature} records uncovered None"));
    }
    let wide = format!("inc({})", vec!["uint8"; 33].join(","));
    let edited = ran_edited(harness("agree"), |r| r.functions[1].signature = wide.clone());
    refused(&edited, "builds none: more than 32 parameter words");
}

/// The harness's report of a constructor check with deployment arguments of more words than the
/// generator builds a constructor's calls of is refused before its trials are generated.
#[test]
fn a_constructor_of_too_many_words_is_refused() {
    for words in [33, 4096] {
        let edited = ran_edited(harness("ctor_agree"), |r| {
            r.deployment.runs[0].args = format!("0x{}", "00".repeat(32 * words));
        });
        refused(&edited, "are not the trials the generator makes from seed");
    }
}

/// The harness's report of a check with more functions than its counts add up to calls of is
/// refused before more calls than they count are built, and one counting more calls than the
/// generator makes before any is built.
#[test]
fn a_check_of_too_many_calls_is_refused() {
    let more_functions = |calls: Option<u64>| {
        ran_edited(harness("agree"), |r| {
            let template = r.functions[1].clone();
            for n in 0..128 {
                let mut f = template.clone();
                f.signature = format!("f{n}(uint256[32])");
                (f.calls, f.compared) = calls.map_or((f.calls, f.compared), |c| (c, c));
                r.calls += f.calls;
                r.compared += f.compared;
                r.functions.push(f);
            }
        })
    };
    refused(&more_functions(None), "calls the report counts");
    refused(&more_functions(Some(950)), "more than the 65536 the generator makes");
}

/// The harness's report of a constructor check whose call 45, a sequence call, shows solc's
/// bytecode returning with empty storage, with only call 46's starting storage changed to
/// `7:1`, is refused: call 46 starts from what call 45 left.
#[test]
fn a_sequence_call_carries_the_call_before() {
    let carried = ran_edited(harness("ctor_deploy_diverge"), |r| {
        let d = r.divergences.iter_mut().find(|d| d.index == 46).unwrap();
        d.call.storage = vec!["7:1".into()];
    });
    refused(&carried, "the generator makes at 46");
}

/// Signatures built from the pieces of canonical types and their near misses, at random, and
/// constructor arguments of every word count up to past the most the generator builds, are each
/// read or refused, never crash the reader.
#[test]
fn malformed_reports_never_crash_the_reader() {
    const PIECES: &[&str] = &[
        "uint",
        "int",
        "bytes",
        "address",
        "bool",
        "string",
        "8",
        "0",
        "7",
        "32",
        "33",
        "256",
        "264",
        "1",
        "2",
        "4294967296",
        "18446744073709551616",
        "+8",
        "-1",
        "[",
        "]",
        "[]",
        "(",
        ")",
        ",",
        "[32]",
        "[33]",
        "[1000000000000]",
        " ",
        "\u{e9}",
    ];
    let mut state = 0x2545f4914f6cdd1du64;
    let mut next = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    let (mut read_ok, mut refused) = (0, 0);
    for _ in 0..4000 {
        let pieces = 1 + next(10);
        let types: String = (0..pieces).map(|_| PIECES[next(PIECES.len())]).collect();
        let edited =
            ran_edited(harness("agree"), |r| r.functions[1].signature = format!("inc({types})"));
        match read(&edited) {
            Ok(_) => read_ok += 1,
            Err(_) => refused += 1,
        }
    }
    for words in 1..=40 {
        for fill in ["00", "ff", "01"] {
            let edited = ran_edited(harness("ctor_agree"), |r| {
                r.deployment.runs[0].args = format!("0x{}", fill.repeat(32 * words));
            });
            match read(&edited) {
                Ok(_) => read_ok += 1,
                Err(_) => refused += 1,
            }
        }
    }
    println!("{read_ok} read, {refused} refused");
    assert_eq!(read_ok + refused, 4000 + 120);
}

/// The harness's report of a constructor check with its three trials padded to 32 words (Lean's
/// records matched) and 22 more functions of 32 words claiming one call each is refused from the
/// counts alone, before any call is built for any number of draws the constructor may take.
/// The constructor's trials padded to 32 words, so they may take any of 393 numbers of draws,
/// and 22 functions of 32 words each claiming `calls` calls.
fn padded_trials_and_wide_functions(calls: u64) -> String {
    padded_trials_and(22, |n| format!("f{n}(uint256[32])"), calls)
}

/// The constructor's trials of the harness's `ctor_agree` padded to 32 words, so they may take
/// any of 393 numbers of draws, with `count` more functions, each named by `signature` and
/// claiming `calls` calls.
fn padded_trials_and(count: usize, signature: impl Fn(usize) -> String, calls: u64) -> String {
    padded_trials_with(None, (0..count).map(|n| (signature(n), calls)).collect())
}

/// The constructor's trials of the harness's `ctor_agree` padded to 32 words, its functions'
/// counts replaced by `counts` when given, and the `added` functions with their counts.
fn padded_trials_with(counts: Option<&[u64]>, added: Vec<(String, u64)>) -> String {
    ran_edited(harness("ctor_agree"), |r| {
        pad_trials(r);
        for (f, n) in r.functions.iter_mut().zip(counts.unwrap_or_default()) {
            (f.calls, f.compared) = (*n, *n);
        }
        let template = r.functions[0].clone();
        for (signature, calls) in added {
            let mut f = template.clone();
            f.signature = signature;
            (f.calls, f.compared) = (calls, calls);
            r.functions.push(f);
        }
        r.calls = r.functions.iter().map(|f| f.calls).sum();
        r.compared = r.functions.iter().map(|f| f.compared).sum();
    })
}

#[test]
fn impossible_counts_are_refused_before_any_call() {
    let edited = padded_trials_and_wide_functions(1);
    let start = std::time::Instant::now();
    refused(
        &edited,
        "function f0(uint256[32]) has 1 calls, where the generator makes 15 to 2802 of it on 3 \
         deployments",
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
}

#[test]
fn possible_counts_too_costly_to_regenerate_are_refused() {
    let edited = padded_trials_and_wide_functions(60);
    let start = std::time::Instant::now();
    refused(
        &edited,
        "regenerating the check takes 1201008 steps, more than the 1048576 the reader takes: two \
         schedules for each of the 393 numbers of draws the constructor's trials may take, each \
         of 1389 calls, 4 starting storages of 16 slots and 25 functions on each of 3 deployments",
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
}

/// The padded trials with 18 functions without parameters, at the counts the generator makes
/// after the constructor's trials took 99 draws, 339 calls in all, are read: within the bound the
/// harness admits its own checks by ([`generator::admit`]). With 80 such functions they are
/// refused by that bound, which the harness refuses the same check by before making a call.
#[test]
fn the_reader_reads_what_the_harness_admits() {
    let sequences = [0, 0, 0, 1, 1, 2, 1, 1, 0, 0, 1, 0, 1, 1, 1, 3, 2, 1];
    let added = sequences.iter().enumerate().map(|(n, s)| (format!("g{n}()"), 15 + s)).collect();
    let edited = padded_trials_with(Some(&[17, 20, 16]), added);
    let start = std::time::Instant::now();
    read(&edited).unwrap();
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    let edited = padded_trials_and(80, |n| format!("g{n}()"), 15);
    refused(
        &edited,
        "regenerating the check takes 1243452 steps, more than the 1048576 the reader takes: two \
         schedules for each of the 393 numbers of draws the constructor's trials may take, each \
         of 1269 calls, 4 starting storages of 16 slots and 83 functions on each of 3 deployments",
    );
}

/// The harness's agreeing report of a constructor check, whose trials may have taken any of 8
/// numbers of draws, with its second deployment leaving 500000 slots on both legs and in Lean's
/// record, is refused before any call is built: each schedule draws three starting storages over
/// those slots, which the bound counts. Reading the report itself takes time in proportion to
/// its size.
#[test]
fn starting_storage_counts_toward_the_bound() {
    let slots: Vec<String> = (0..500_000u32).map(|k| format!("{k:x}:1")).collect();
    let edited = ran_edited(harness("ctor_agree"), |r| {
        let run = &mut r.deployment.runs[1];
        (run.solc, run.solar) =
            (Deployed::Storage(slots.clone()), Deployed::Storage(slots.clone()));
        r.lean.log = r.lean.log.replacen(
            "DEPLOYW 1,0 returned st=0:1,1:1\n",
            &format!("DEPLOYW 1,0 returned st={}\n", slots.join(",")),
            1,
        );
    });
    refused(
        &edited,
        "regenerating the check takes 32002144 steps, more than the 1048576 the reader takes: two \
         schedules for each of the 8 numbers of draws the constructor's trials may take, each of \
         69 calls, 4 starting storages of 500014 slots and 3 functions on each of 3 deployments",
    );
}

/// Pads the constructor's trials of the harness's `ctor_agree` to 32 words, with Lean's records
/// matched, so they may take any of 393 numbers of draws.
fn pad_trials(r: &mut Report) {
    let pad = |hex: &str| format!("{hex}{}", "00".repeat(32 * 32 - (hex.len() - 2) / 2));
    for run in &mut r.deployment.runs {
        run.args = pad(&run.args);
    }
    let zeros = ",0".repeat(30);
    for k in ["0", "1", "2"] {
        r.lean.log =
            r.lean.log.replacen(&format!("DEPLOYW {k},0 "), &format!("DEPLOYW {k},0{zeros} "), 1);
    }
}

/// The CPU time this thread spends on `work`, as the scheduler counts it
/// (`/proc/thread-self/schedstat`), or the wall time where it counts none, and what it gives.
#[allow(clippy::disallowed_methods)] // The scheduler's counter, not a source the compiler loads.
fn timed<T>(work: impl FnOnce() -> T) -> (T, std::time::Duration) {
    let on_cpu = || {
        let stat = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
        stat.split(' ').next()?.parse::<u64>().ok()
    };
    let (cpu, wall) = (on_cpu(), std::time::Instant::now());
    let done = work();
    let spent = match (cpu, on_cpu()) {
        (Some(start), Some(end)) => std::time::Duration::from_nanos(end - start),
        _ => wall.elapsed(),
    };
    (done, spent)
}

/// Refuses `body` for `why` in at most 1.5 times the CPU time (plus 0.1 s) of refusing `control`,
/// a body as large that is refused before the work under test, and twice `once`, work done once
/// that the control does not do; returning the refusal.
fn refused_within(body: &str, why: &str, control: &str, once: std::time::Duration) -> String {
    let (refused, base) = timed(|| read(control));
    assert!(refused.is_err(), "the control reads");
    let (read, spent) = timed(|| read(body));
    let bound = base * 3 / 2 + once * 2 + std::time::Duration::from_millis(100);
    assert!(spent < bound, "{spent:?} against {base:?} and {once:?}");
    let e = read.unwrap_err();
    assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(why), "{why}: {e}");
    e.to_string()
}

/// The harness's report of a Counter diverging on `inc(uint256)` after 132000 functions
/// without calls, with 60024 diverging calls of `inc(uint256)`, finds each call's function by
/// its signature: reading every row takes time in proportion to the rows, not to the rows
/// times the functions.
#[test]
fn diverging_calls_find_their_function_by_signature() {
    let edited = |listed: &[&str]| {
        diverging_edited(|r| {
            let mut pad = r.functions[0].clone();
            (pad.calls, pad.compared) = (0, 0);
            let pads: Vec<_> = (0..132_000)
                .map(|n| {
                    pad.signature = format!("p{n}()");
                    pad.clone()
                })
                .collect();
            r.incomplete_functions = pads.iter().map(|f| f.signature.clone()).collect();
            r.incomplete_functions.extend(listed.iter().map(|f| f.to_string()));
            r.functions.splice(1..1, pads);
            let inc = r.functions.last_mut().unwrap();
            (inc.calls, inc.compared) = (60_024, 60_024);
            let row = r.divergences[0].clone();
            r.divergences = (0..60_024)
                .map(|index| {
                    let mut d = row.clone();
                    d.index = index;
                    d
                })
                .collect();
            r.calls = r.functions.iter().map(|f| f.calls).sum();
            r.compared = r.calls;
        })
    };
    let why = "function p0() has 0 calls, where the generator makes 5 to 54 of it on 1 deployments";
    let control = edited(&["x()"]);
    refused_within(&edited(&[]), why, &control, Default::default());
    // The control is refused before the diverging calls, showing only the first functions.
    let why = "not a solar-certify document: incomplete functions [\"p0()\", \"p1()\", \"p2()\", \"p3()\", .. 131997 more] are \
               not the functions with no call compared [\"p0()\", \"p1()\", \"p2()\", \"p3()\", \
               .. 131996 more]";
    assert_eq!(read(&control).unwrap_err().to_string(), why);
}

/// The padded trials with `a()` alone, at the 39 calls the generator makes of it whatever
/// number of draws they took, and one diverging call at index 0 that starts from `storage`.
fn padded_trials_diverging_from(storage: Vec<String>) -> String {
    padded_trials_diverging("a()", vec![(0, "a()".into(), calldata("a()", 0), storage)])
}

/// The padded trials with `signature` alone, at the 39 calls the generator makes of it whatever
/// number of draws they took (on 3 deployments: 15 single calls, then sequences of 6 calls from
/// index 15), with a diverging call at each of `rows`' indices, of its function, call data and
/// starting storage.
fn padded_trials_diverging(
    signature: &str,
    rows: Vec<(u64, String, String, Vec<String>)>,
) -> String {
    let Document::SourceDifferential(SourceDifferential::Ran(diverging)) = harness("call_diverge")
    else {
        unreachable!()
    };
    ran_edited(harness("ctor_agree"), |r| {
        pad_trials(r);
        r.functions.truncate(1);
        r.functions[0].signature = signature.into();
        (r.functions[0].calls, r.functions[0].compared) = (39, 39);
        (r.calls, r.compared) = (39, 39);
        r.divergences = rows
            .into_iter()
            .map(|(index, function, calldata, storage)| {
                let mut d = diverging.divergences[0].clone();
                (d.index, d.function) = (index, function);
                (d.call.calldata, d.call.storage) = (calldata, storage);
                d
            })
            .collect();
        r.verdict = Verdict::Diverge;
    })
}

/// A diverging call listing 500000 starting storage entries, where the generator's call at its
/// index starts from the first deployment's empty storage after each of the 393 numbers of
/// draws, is refused once, showing only the first entries; with the empty storage it reads.
#[test]
fn a_mismatched_call_is_shown_once_and_briefly() {
    let entries: Vec<String> = (0..500_000u32).map(|k| format!("{k:x}:1")).collect();
    let edited = padded_trials_diverging_from(entries);
    // Refused before the diverging call is regenerated, after its storage is read.
    let control = edited.replacen("\"solc_resource_limited\":0", "\"solc_resource_limited\":5", 1);
    assert_ne!(control, edited);
    let why = format!(
        "divergence 0 is the call a() CallDoc {{ calldata: \"{}\", value: \"0\", storage: \
         [\"0:1\", \"1:1\", \"2:1\", \"3:1\", .. 499996 more] }}, not the call a() CallDoc {{ \
         calldata: \"{0}\", value: \"0\", storage: [] }} the generator makes at 0 from seed 1",
        calldata("a()", 0)
    );
    assert!(refused_within(&edited, &why, &control, Default::default()).len() < 1024);
    read(&padded_trials_diverging_from(vec![])).unwrap();
}

/// A function whose signature is 4 MB, with one diverging call whose call data is not the
/// generator's, is refused in about the time it takes to read: its selector is hashed once,
/// not on each of the 393 numbers of draws. With the generator's call data it reads.
#[test]
fn each_selector_is_hashed_once() {
    let signature = format!("a{}()", "x".repeat(4 << 20));
    let edited = |data: String| {
        padded_trials_diverging(&signature, vec![(0, signature.clone(), data, vec![])])
    };
    let wrong = edited(calldata("a()", 0));
    let control = wrong.replacen("\"solc_resource_limited\":0", "\"solc_resource_limited\":5", 1);
    assert_ne!(control, wrong);
    let shown = format!("a{}.. (4194307 bytes)", "x".repeat(95));
    let why = format!(
        "divergence 0 is the call {shown} CallDoc {{ calldata: \"{}\", value: \"0\", storage: \
         [] }}, not the call {shown} CallDoc {{ calldata: \"{}\", value: \"0\", storage: [] }} \
         the generator makes at 0 from seed 1",
        calldata("a()", 0),
        calldata(&signature, 0)
    );
    // Its selector, hashed once.
    let once = timed(|| keccak256(signature.as_bytes())).1;
    assert!(refused_within(&wrong, &why, &control, once).len() < 1024);
    read(&edited(calldata(&signature, 0))).unwrap();
}

/// A sequence call after one that did not diverge, listing 500000 starting storage entries,
/// and a diverging call after it whose call data is not the generator's, are refused in about
/// the time it takes to read: nothing shows where the first starts, so its storage is not
/// compared on each of the 393 numbers of draws. With the generator's call data it reads.
#[test]
fn an_unknown_sequence_start_is_not_compared() {
    let entries: Vec<String> = (0..500_000u32).map(|k| format!("{k:x}:1")).collect();
    let edited = |data: String| {
        padded_trials_diverging(
            "a()",
            vec![
                (16, "a() (sequence)".into(), calldata("a()", 0), entries.clone()),
                (20, "a() (sequence)".into(), data, vec![]),
            ],
        )
    };
    let wrong = edited(calldata("b()", 0));
    let control = wrong.replacen("\"solc_resource_limited\":0", "\"solc_resource_limited\":5", 1);
    assert_ne!(control, wrong);
    let why = format!(
        "divergence 1 is the call a() (sequence) CallDoc {{ calldata: \"{}\", value: \"0\", \
         storage: [] }}, not the call a() (sequence) CallDoc {{ calldata: \"{}\", value: \"0\", \
         storage: [] }} the generator makes at 20 from seed 1",
        calldata("b()", 0),
        calldata("a()", 0)
    );
    assert!(refused_within(&wrong, &why, &control, Default::default()).len() < 1024);
    read(&edited(calldata("a()", 0))).unwrap();
}

/// A sequence call after a diverging one whose solc leg leaves 250000 slots, showing the 250000
/// it carries from there, and a diverging call after it whose call data is not the generator's,
/// are refused in about the time it takes to read: what it carries is rendered and compared to
/// its row once, not on each of the 393 numbers of draws. With the generator's call data it
/// reads.
#[test]
fn carried_storage_is_compared_once() {
    let entries: Vec<String> = (0..250_000u32).map(|k| format!("{k:x}:1")).collect();
    let left = format!("returned out=0x logs=[] storage={{{}}}", entries.join(","));
    let edited = |data: String| {
        let mut body = padded_trials_diverging(
            "a()",
            vec![
                (16, "a() (sequence)".into(), calldata("a()", 0), vec![]),
                (17, "a() (sequence)".into(), calldata("a()", 0), entries.clone()),
                (20, "a() (sequence)".into(), data, vec![]),
            ],
        );
        // The first row's legs but solar's.
        for leg in ["solc", "solidcore", "solidcore_runtime"] {
            let shown = format!("\"{leg}\":\"returned out=0x logs=[] storage={{0:1}}\"");
            assert!(body.contains(&shown));
            body = body.replacen(&shown, &format!("\"{leg}\":\"{left}\""), 1);
        }
        body
    };
    let wrong = edited(calldata("b()", 0));
    let control = wrong.replacen("\"solc_resource_limited\":0", "\"solc_resource_limited\":5", 1);
    assert_ne!(control, wrong);
    let why = format!(
        "divergence 2 is the call a() (sequence) CallDoc {{ calldata: \"{}\", value: \"0\", \
         storage: [] }}, not the call a() (sequence) CallDoc {{ calldata: \"{}\", value: \"0\", \
         storage: [] }} the generator makes at 20 from seed 1",
        calldata("b()", 0),
        calldata("a()", 0)
    );
    assert!(refused_within(&wrong, &why, &control, Default::default()).len() < 1024);
    read(&edited(calldata("a()", 0))).unwrap();
}
