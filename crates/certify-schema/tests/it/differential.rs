//! The source differential's report: the three shapes of its examples, and what the reader
//! refuses of it.

use super::{envelope, examples};
use alloy_primitives::{hex, keccak256};
use solar_certify_schema::{
    Document, Envelope, Kind, ReadError, VERSION,
    differential::{
        CallDoc, ConstructStatus, Deployed, Divergence, DivergenceKind, Report, Reverted,
        SourceDifferential, Stopped, StoppedVerdict, Verdict,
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
    refused(&ran.replacen(r#""fuel":4096,"#, "", 1), "missing field `fuel`");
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
    refused(&diverge.replacen("solc-vs-solar", "solc-vs-solc", 1), "solc-vs-solc");
    refused(&diverge.replacen(r#""reverted""#, r#""aborted""#, 1), "did not match any variant");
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
    let args = format!("{:064x}", 7);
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

/// The kind is new at its version: no earlier version reads it.
#[test]
fn source_differential_reads_only_at_its_version() {
    assert_eq!(readable_versions(Kind::SourceDifferential).collect::<Vec<_>>(), [VERSION]);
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
    let functions = "[\n      \"deposit()\",\n      \"withdraw(uint256)\"\n    ]";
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

/// The agreeing example with one call on which solar's bytes return other data: a consistent
/// report of a diverging call.
fn with_diverging_call(r: &mut Report) {
    let solc = "returned out=0x01 logs=[] storage={}";
    r.divergences = vec![Divergence {
        index: 3,
        function: "echo(bool,uint256)".into(),
        kinds: vec![DivergenceKind::SolarVsSolidcore, DivergenceKind::SolcVsSolar],
        call: CallDoc {
            calldata: calldata("echo(bool,uint256)", 2),
            value: "0".into(),
            storage: vec![],
        },
        solc: solc.into(),
        solar: "returned out=0x02 logs=[] storage={}".into(),
        solidcore: solc.into(),
        solidcore_runtime: solc.into(),
    }];
    r.verdict = Verdict::Diverge;
}

/// The unedited examples, and the agreeing one with a consistent diverging call, read.
#[test]
fn consistent_differentials_read() {
    for document in
        [examples::example(Kind::SourceDifferential), examples::diverging_differential()]
    {
        read(&body(document)).unwrap();
    }
    let text = ran_edited(examples::example(Kind::SourceDifferential), with_diverging_call);
    let Document::SourceDifferential(d) = read(&text).unwrap().document else { unreachable!() };
    assert_eq!(d.verdict(), Verdict::Diverge);
}

/// The deployment's divergences are its runs': the diverging example with them cleared and
/// `agree` is refused, though its run still records solc-vs-solar.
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
            r.deployment.divergences.push(DivergenceKind::SolcVsSolidcore);
        }),
        "are not its runs'",
    );
}

/// A run's divergences are what it shows: solc's and solar's deployments differing, and with
/// no constructor arguments solc's storage and SolidCore's construction differing.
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
    // Without constructor arguments, SolidCore's construction left other storage.
    refused(
        &ran_edited(agree(), |r| r.deployment.solidcore = Some(vec!["0:1".into()])),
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

/// The call counts are the functions' rows: the agreeing example with 0 generated calls and 64
/// compared is refused, as is any other count the rows do not sum to.
#[test]
fn call_counts_are_the_functions() {
    let agree = || examples::example(Kind::SourceDifferential);
    refused(&ran_edited(agree(), |r| r.calls = 0), "calls 0 are not its functions' 64");
    refused(&ran_edited(agree(), |r| r.calls = 65), "calls 65 are not its functions' 64");
    refused(&ran_edited(agree(), |r| r.compared = 63), "compared 63 is not its functions' 64");
    refused(
        &ran_edited(agree(), |r| {
            r.calls = 65;
            r.functions[0].calls = 65;
        }),
        "compared 64 and skipped 0 and 0 are not its calls 65",
    );
    refused(
        &ran_edited(agree(), |r| {
            r.functions[0].calls = 63;
            r.calls = 63;
        }),
        "compares 64 of 63 calls",
    );
    refused(
        &ran_edited(agree(), |r| r.solc_resource_limited = 1),
        "solc_resource_limited 1 is not between 0 and 0",
    );
    refused(
        &ran_edited(agree(), |r| {
            r.compared = 63;
            r.functions[0].compared = 63;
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
        "uncovered function echo(bool,uint256) has 64 calls",
    );
    refused(
        &ran_edited(agree(), |r| {
            let mut f = r.functions[0].clone();
            f.calls = 0;
            f.compared = 0;
            r.functions.push(f);
            r.incomplete_functions = vec!["echo(bool,uint256)".into()];
            r.verdict = Verdict::Incomplete;
        }),
        "function echo(bool,uint256) is listed twice",
    );
}

/// A diverging call's kinds are what its legs show, and it is a compared call of a function.
#[test]
fn diverging_calls_show_their_kinds() {
    let edited = |edit: fn(&mut Report)| {
        ran_edited(examples::example(Kind::SourceDifferential), |r| {
            with_diverging_call(r);
            edit(r);
        })
    };
    refused(
        &edited(|r| r.divergences[0].kinds = vec![DivergenceKind::SolcVsSolar]),
        "divergence 0's kinds [SolcVsSolar] are not what its legs show",
    );
    refused(
        &edited(|r| r.divergences[0].solar = r.divergences[0].solc.clone()),
        "are not what its legs show",
    );
    refused(&edited(|r| r.divergences[0].kinds.clear()), "are not what its legs show");
    refused(
        &edited(|r| r.divergences[0].solar = "resource limit (OutOfGas(Basic))".into()),
        "divergence 0's solar leg \"resource limit (OutOfGas(Basic))\" is not one the harness \
         compares",
    );
    refused(
        &edited(|r| r.divergences[0].function = "nope()".into()),
        "calls nope(), which is no function",
    );
    refused(&edited(|r| r.divergences[0].index = 64), "divergence 0's index 64 is not");
    refused(
        &edited(|r| {
            let again = r.divergences[0].clone();
            r.divergences.push(again);
        }),
        "divergence 1's index 3 is not",
    );
    refused(
        &edited(|r| {
            r.functions[0].compared = 0;
            r.compared = 0;
            r.skipped_resource_limit = 64;
            r.incomplete_functions = vec!["echo(bool,uint256)".into()];
        }),
        "function echo(bool,uint256) has 1 diverging calls but 0 compared",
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
            r.deployment.runs[1].solc = Deployed::Reverted(Reverted::Reverted);
        }),
        "deployment run 1's divergences [SolcVsSolar] are not what it shows",
    );
}

/// The deployments are the generator's: one with `0x` for a constructor without arguments, else
/// one to three lists of the same number of words, the first all zero.
#[test]
fn deployments_are_the_generators() {
    let agree = || examples::example(Kind::SourceDifferential);
    let diverge = examples::diverging_differential;
    refused(
        &ran_edited(agree(), |r| {
            let run = r.deployment.runs[0].clone();
            r.deployment.runs.push(run);
        }),
        "a constructor without arguments is deployed once, not 2 times",
    );
    refused(&ran_edited(diverge(), |r| r.deployment.runs.swap(0, 1)), "the first all zero");
    refused(
        &ran_edited(diverge(), |r| r.deployment.runs[1].args.push_str("00")),
        "lists of the same words",
    );
    refused(
        &ran_edited(diverge(), |r| r.deployment.runs[1].args = "0x".into()),
        "lists of the same words",
    );
    refused(
        &ran_edited(diverge(), |r| {
            let run = r.deployment.runs[0].clone();
            r.deployment.runs.extend([run.clone(), run]);
        }),
        "are not one to 3 lists",
    );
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
            &ran_edited(examples::diverging_differential(), |r| {
                r.deployment.solidcore = Some(storage)
            }),
            "SolidCore's construction storage",
        );
    }
}

/// A function the generator covers has at least five calls per deployment solc returned on.
#[test]
fn covered_functions_have_their_calls() {
    refused(
        &ran_edited(examples::example(Kind::SourceDifferential), |r| {
            (r.calls, r.compared) = (4, 4);
            (r.functions[0].calls, r.functions[0].compared) = (4, 4);
        }),
        "function echo(bool,uint256) has 4 calls, below 5 for each of 1 deployments",
    );
    refused(
        &ran_edited(examples::diverging_differential(), |r| {
            (r.calls, r.compared) = (9, 9);
            (r.functions[0].calls, r.functions[0].compared) = (9, 9);
        }),
        "function count() has 9 calls, below 5 for each of 2 deployments",
    );
}

/// The agreeing example with a diverging call, edited by `edit`.
fn diverging_edited(edit: impl FnOnce(&mut Report)) -> String {
    ran_edited(examples::example(Kind::SourceDifferential), |r| {
        with_diverging_call(r);
        edit(r);
    })
}

/// A diverging call is a call the generator makes of its function: its selector and whole
/// words, a value of 0, 1 or 1000 (0 in a sequence), and each storage slot once.
#[test]
fn diverging_calls_are_calls_of_their_function() {
    refused(
        &diverging_edited(|r| r.divergences[0].call.calldata = calldata("echo(uint256,bool)", 2)),
        "does not start with its selector",
    );
    refused(
        &diverging_edited(|r| r.divergences[0].call.calldata.push_str("00")),
        "is not a selector and words",
    );
    refused(
        &diverging_edited(|r| r.divergences[0].call.calldata = "0x".into()),
        "call data of 0 bytes is not a selector and words",
    );
    refused(
        &diverging_edited(|r| r.divergences[0].call.calldata.make_ascii_uppercase()),
        "is not 0x and lowercase hex",
    );
    refused(
        &diverging_edited(|r| r.divergences[0].call.value = "2".into()),
        "value \"2\" is not one of",
    );
    refused(&diverging_edited(|r| r.divergences[0].call.value = "0x1".into()), "is not one of");
    refused(
        &diverging_edited(|r| {
            r.divergences[0].function.push_str(" (sequence)");
            r.divergences[0].index = 63;
            r.divergences[0].call.value = "1".into();
        }),
        r#"value "1" is not one of ["0"]"#,
    );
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
            r.divergences[0].call.storage = vec!["0:5".into(), "1:0".into()];
            r.divergences[0].solar = "failed out=0x logs=[] storage={0:5}".into();
        }) as fn(&mut Report),
        |r| r.divergences[0].solar = "returned out=0x02 logs=[1,2,3,4/ff] storage={}".into(),
        |r| {
            r.divergences[0].solc = "resource limit (OutOfGas(Basic))".into();
            r.divergences[0].kinds = vec![DivergenceKind::SolarVsSolidcore];
            r.divergences[0].solidcore = "returned out=0x01 logs=[] storage={}".into();
            r.solc_resource_limited = 1;
        },
    ] {
        read(&diverging_edited(edit)).unwrap();
    }
}

/// Single calls come before sequences: a sequence call among the first five calls per deployment
/// and covered function, or a single call after a sequence call, is refused.
#[test]
fn sequences_follow_single_calls() {
    refused(
        &diverging_edited(|r| r.divergences[0].function.push_str(" (sequence)")),
        "divergence 0 is a sequence call at 3, among the first 5 single calls",
    );
    refused(
        &diverging_edited(|r| {
            let mut single = r.divergences[0].clone();
            single.index = 10;
            r.divergences[0].function.push_str(" (sequence)");
            r.divergences[0].index = 9;
            r.divergences.push(single);
        }),
        "divergence 1 is a single call after a sequence call",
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
        &text(Stopped {
            functions: Some(vec!["deposit()".into(), "deposit()".into()]),
            ..s.clone()
        }),
        "function deposit() is listed twice",
    );
    read(&text(Stopped { verdict: StoppedVerdict::Error, functions: None, ..s })).unwrap();
}
