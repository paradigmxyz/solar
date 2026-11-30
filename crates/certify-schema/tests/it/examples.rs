//! One example document of every kind, from Entry's certification (`echo(bool,uint256)`).

use solar_certify_schema::{
    Document, Hex, Int, Kind, Sha256, Word,
    binding::{
        AllowedPatch, Base, BindingInventory, BindingReport, ControlResult, DigestChain, Expect,
        ExpectedCompiler, ImportDigest, InputKind, Job, JobResult, Outcome, Pair, PairResult,
        StageDigest,
    },
    cert::{AsmCert, AsmRoute, Cert, FixedFuel, FuelVerdict, Limit},
    interface::{self, EntryKind, Interface, Mutability, Param, Span, Tag, WordType},
    lean::{LeanReport, ReplayChecker, ReplayReceipt, ReplayShard, TheoremResult, TheoremStatus},
    loops::{FunctionHeads, HeadOptions, HeadTerm, HeadVar, Loop, LoopHeads, VarKind},
    manifest::{
        Bytecode, Compiler, Schedule, ScheduledBlock, ScheduledCall, ScheduledFunction, Slot,
        SourceFile, StageEntry, StageKind, StageManifest,
    },
    pins::{BinaryPin, GitPin, PackagePin, Pins, SolcPin, ToolchainPin},
    request::{
        CertifyRequest, DocumentRef, FunctionRoute, LeanOptions, Negative, Route, SucceedsWitness,
        Tier,
    },
    run::{Admission, Blocked, Code, Hashes, Record, RunManifest, Status, Verdict},
    source::{Bound, Cmp, Counter, Feature, LoopKind, Recursion, SourceFacts, SourceLoop, Step},
    spec::{
        BinOp, Bundle, ContractExport, ContractSpec, EnvVar, FnFacts, FnSpec, MappingSlots, Place,
        SpecExport, SpecManifest, Term, Ty,
    },
    stage::{
        Program, Stage,
        evm::{self, Instr, MemoryOp, Op},
        machine::Effect,
        mir::{self, Inst, Operand, Terminator},
    },
};
use std::collections::BTreeMap;

fn sha(byte: u8) -> Sha256 {
    Sha256([byte; 32])
}

fn span(start: u32, end: u32, line: u32, column: u32) -> Span {
    Span { file: "Entry.sol".into(), start, end, line, column }
}

const RUNTIME: &str = "346031575f3560e01c80638f51edf8036031576044361060016004351117603157600435156031576024355f5260205ff35b5f5ffd";

fn word(n: u64) -> Word {
    Word::from_u64(n)
}

fn value(id: u32) -> Operand {
    Operand::Value { id }
}

fn konst(n: u64) -> Operand {
    Operand::Const { word: word(n) }
}

fn push(n: u64) -> Instr {
    Instr::Op { op: MemoryOp::Stack { op: Op::Push { value: word(n) } } }
}

fn replay() -> ReplayReceipt {
    ReplayReceipt {
        closure: 36504,
        replayed_count: 36504,
        trusted_count: 0,
        trusted: BTreeMap::new(),
        unaccounted: vec![],
        unit: "constants".into(),
        theorem: "Certified.entry_f4f02513.Final.final".into(),
        statement: "Certified.entry_f4f02513.Final.Statement".into(),
        closure_sha256: sha(0xe3),
        kinds: [("definition".to_string(), 21679), ("theorem".to_string(), 14825)].into(),
        theorem_proofs: 14825,
        axioms: vec!["Classical.choice".into(), "Quot.sound".into(), "propext".into()],
        axioms_allowed: vec!["propext".into(), "Classical.choice".into(), "Quot.sound".into()],
        sorry_present: false,
        constants: vec![
            ("Nat".into(), "inductive".into()),
            ("Nat.add".into(), "definition".into()),
        ],
        shards: vec![ReplayShard {
            shard: 0,
            of: 1,
            proofs_checked: 14825,
            proofs_sha256: sha(0x11),
            out_sha256: sha(0x12),
            exit: 0,
        }],
        checker: ReplayChecker {
            path: "/opt/lean/bin/lean".into(),
            sha256: sha(0x13),
            tool: "tools/certify/replay_closure.lean".into(),
            tool_sha256: sha(0x14),
            run: "lean --run replay_closure.lean".into(),
            exit: 0,
        },
        toolchain: "/opt/lean".into(),
    }
}

fn verdict() -> Verdict {
    Verdict {
        status: Status::Certified,
        tier: Some("certified".into()),
        name: "entry_f4f02513".into(),
        contract: Some("Entry".into()),
        theorem: Some("Certified.entry_f4f02513.Final.final".into()),
        statement: Some("Certified.entry_f4f02513.Final.Statement".into()),
        blocked: vec![],
        record: Some("runs/spec-rec/record.json".into()),
        line:
            "CERTIFIED: entry_f4f02513: the requested tier holds (record runs/spec-rec/record.json)"
                .into(),
        exit: 0,
    }
}

fn admission() -> Admission {
    Admission {
        unit: "certify".into(),
        cgroup: "/system.slice/entry-ship.service".into(),
        memory_max: 42949672960,
        swap_max: 0,
        pid: 20587,
        processes: Some(4),
        memory_peak: None,
    }
}

/// An example of `kind`.
pub(crate) fn example(kind: Kind) -> Document {
    match kind {
        Kind::Stage => Stage {
            contract: "Entry".into(),
            index: 0,
            pass: "lower-evm-shaped".into(),
            program: Program::Mir(mir::Module {
                functions: vec![mir::Function {
                    name: "echo".into(),
                    blocks: vec![
                        mir::Block {
                            phis: vec![],
                            insts: vec![
                                Inst::Effect {
                                    dst: Some(1),
                                    effect: Effect::Callvalue,
                                    args: vec![],
                                },
                                Inst::Pure { dst: 2, op: Op::Iszero, args: vec![value(1)] },
                            ],
                            term: Terminator::Branch { condition: value(2), yes: 1, no: 2 },
                        },
                        mir::Block {
                            phis: vec![(3, vec![(0, konst(32))])],
                            insts: vec![Inst::Effect {
                                dst: None,
                                effect: Effect::Mstore,
                                args: vec![konst(0), value(3)],
                            }],
                            term: Terminator::Ret { offset: konst(0), size: konst(32) },
                        },
                        mir::Block {
                            phis: vec![],
                            insts: vec![],
                            term: Terminator::Revert { offset: konst(0), size: konst(0) },
                        },
                    ],
                    params: vec![],
                    entry_heap: Some(word(128)),
                }],
                entry: 0,
            }),
        }
        .into(),
        Kind::StageManifest => StageManifest {
            contract: "Entry".into(),
            namespace: "SolarTV.Export.entry_f4f02513.Entry".into(),
            sources: vec![SourceFile { path: "Entry.sol".into(), sha256: sha(0xf4) }],
            compiler: Compiler {
                version: "0.8.39+commit.43f3cbb9.solar.0.3.1-dev".into(),
                commit: Some("43f3cbb9da114a05fba1ce93bf913514a50d644a".into()),
                tree_clean: true,
                binary_sha256: sha(0xc3),
                profile: "release".into(),
            },
            arguments: ["Entry.sol", "-Ogas", "--evm-version", "osaka", "--emit=bin-runtime"]
                .map(String::from)
                .to_vec(),
            evm_version: "osaka".into(),
            optimization: "gas".into(),
            stages: vec![
                StageEntry {
                    file: "Stage0.json".into(),
                    sha256: sha(0xaf),
                    definition: "stage0".into(),
                    kind: StageKind::Mir,
                    index: 0,
                    pass: "lower-evm-shaped".into(),
                    pass_run: 0,
                    previous: None,
                },
                StageEntry {
                    file: "Mir1.json".into(),
                    sha256: sha(0xb2),
                    definition: "mir1".into(),
                    kind: StageKind::Mir,
                    index: 1,
                    pass: "dce".into(),
                    pass_run: 1,
                    previous: Some("Stage0.json".into()),
                },
                StageEntry {
                    file: "Sched.json".into(),
                    sha256: sha(0xd9),
                    definition: "sched".into(),
                    kind: StageKind::Sched,
                    index: 0,
                    pass: "stack-schedule".into(),
                    pass_run: 0,
                    previous: Some("Mir1.json".into()),
                },
            ],
            bytecode: Bytecode { hex: RUNTIME.parse().unwrap(), sha256: sha(0xb9), code_end: 53 },
            data: vec![],
            immutables: vec![],
            remappings: vec![],
            source_closure_sha256: Some(solar_certify_schema::manifest::closure_sha256(
                &[SourceFile { path: "Entry.sol".into(), sha256: sha(0xf4) }],
                &[],
            )),
        }
        .into(),
        Kind::Schedule => Schedule {
            contract: "Entry".into(),
            functions: vec![ScheduledFunction {
                function: 0,
                entry: Some(0),
                returns: false,
                rebuilt: false,
                unsupported: None,
                blocks: vec![ScheduledBlock {
                    block: 1,
                    start: Some((2, 0)),
                    layout: vec![Slot::Value(3), Slot::Ret, Slot::Junk],
                    floating: false,
                    continues: None,
                }],
                calls: vec![ScheduledCall {
                    block: 1,
                    return_block: Some(3),
                    below: vec![Slot::Ret],
                }],
            }],
        }
        .into(),
        Kind::Interface => Interface {
            contract: "Entry".into(),
            concrete: true,
            functions: vec![interface::Function {
                name: "echo".into(),
                signature: "echo(bool,uint256)".into(),
                selector: 0x8f51edf8,
                kind: EntryKind::Function,
                inputs: vec![
                    Param {
                        name: "enabled".into(),
                        abi_type: "bool".into(),
                        words: Some(vec![WordType::Bool]),
                    },
                    Param {
                        name: "value".into(),
                        abi_type: "uint256".into(),
                        words: Some(vec![WordType::Uint { bits: 256 }]),
                    },
                ],
                outputs: vec![Param {
                    name: "result".into(),
                    abi_type: "uint256".into(),
                    words: Some(vec![WordType::Uint { bits: 256 }]),
                }],
                mutability: Mutability::Pure,
                declared_in: "Entry".into(),
                natspec: vec![Tag {
                    tag: "custom:ensures".into(),
                    text: "result == value".into(),
                    span: span(40, 72, 3, 5),
                }],
                span: span(80, 210, 4, 5),
            }],
            events: vec![],
            constructor: None,
            fallback: None,
            receive: false,
            immutables: vec![],
            storage: vec![],
            linearization: vec!["Entry".into()],
            natspec: vec![],
        }
        .into(),
        Kind::SpecExport => {
            let result_is_value = Term::Bin {
                op: BinOp::Eq,
                a: Box::new(Term::Ret { i: 0 }),
                b: Box::new(Term::Arg { i: 1 }),
            };
            SpecExport {
                manifest: SpecManifest {
                    source: "Entry.sol".into(),
                    source_sha256: sha(0xf4),
                    compiler: "0.8.39+commit.43f3cbb9.solar.0.3.1-dev".into(),
                    options: vec![],
                    bytecode_sha256: String::new(),
                },
                contracts: vec![ContractExport {
                    name: "Entry".into(),
                    bundle: Bundle {
                        spec: ContractSpec {
                            name: "Entry".into(),
                            fns: vec![],
                            invariants: vec![],
                            ghosts: vec![],
                            specs: vec![FnSpec {
                                name: "Entry.echo".into(),
                                selector: 0x8f51edf8,
                                params: vec![Ty::Bool, Ty::Uint { bits: 256 }],
                                rets: vec![Ty::Uint { bits: 256 }],
                                payable: false,
                                requires: vec![],
                                ensures: vec![result_is_value],
                                succeeds_if: vec![Term::Bin {
                                    op: BinOp::And,
                                    a: Box::new(Term::Bin {
                                        op: BinOp::Eq,
                                        a: Box::new(Term::Env { v: EnvVar::Value }),
                                        b: Box::new(Term::Lit { v: Int::from(0) }),
                                    }),
                                    b: Box::new(Term::Load {
                                        place: Place::Entry {
                                            base: Box::new(Place::Slot { n: Int::from(0) }),
                                            key: Box::new(Term::Arg { i: 0 }),
                                        },
                                        offset: Box::new(Term::Lit { v: Int::from(0) }),
                                        size: 32,
                                        ty: Ty::Bool,
                                    }),
                                }],
                                ghost_sets: vec![],
                            }],
                            ctor: None,
                        },
                        fuel: 64,
                    },
                    facts: vec![FnFacts {
                        name: "Entry.echo".into(),
                        selector: 0x8f51edf8,
                        slots: MappingSlots { flat: vec![Int::from(0)], nested: vec![] },
                        succeeds_if_nonpayable: true,
                        env: vec![EnvVar::Value],
                    }],
                    ctor_refused: None,
                    ghost_refused: vec![],
                    ctor_ghost_sets: vec![],
                    ctor_ghost_sets_declared: false,
                    ctor_export: None,
                }],
                trusted: vec![],
            }
            .into()
        }
        Kind::LoopHeads => LoopHeads {
            source: SourceFile { path: "Bump.sol".into(), sha256: sha(0x42) },
            compiler: "0.8.35".into(),
            options: HeadOptions {
                strict: false,
                infer: true,
                infer_absint: true,
                infer_bound_measures: false,
                only: None,
                dry_run: true,
            },
            functions: vec![FunctionHeads {
                function: "Bump.bump".into(),
                status: "verified".into(),
                loops: vec![Loop {
                    span: Span {
                        file: "Bump.sol".into(),
                        start: 120,
                        end: 180,
                        line: 7,
                        column: 9,
                    },
                    occurrence: 0,
                    vars: vec![HeadVar {
                        name: "i".into(),
                        kind: VarKind::Local,
                        havocked: true,
                        sort: "Int".into(),
                        head: HeadTerm::Ssa("i@3".into()),
                        entry: HeadTerm::Term("0".into()),
                        head_length: None,
                        entry_length: None,
                        slot: None,
                        offset: None,
                        ty: None,
                    }],
                }],
                failures: vec![],
            }],
            exporter_sha256: Some(sha(0xf4)),
        }
        .into(),
        Kind::SourceFacts => SourceFacts {
            contract: "Bump".into(),
            loops: vec![SourceLoop {
                function: "Bump.bump".into(),
                kind: LoopKind::For,
                span: Span { file: "Bump.sol".into(), start: 120, end: 180, line: 7, column: 9 },
                depth: 0,
                creation_only: false,
                counter: Some(Counter {
                    var: "i".into(),
                    bits: 256,
                    init: Bound::Literal(Int::from(0)),
                    step: Step::Increment,
                    cmp: Cmp::Lt,
                    limit: Bound::Arg(0),
                    checked: false,
                }),
                trip_count: None,
                body: vec![],
                invariants: vec![],
            }],
            recursion: vec![Recursion {
                functions: vec!["Bump.sum".into()],
                decreases: Some("n".into()),
                span: Span { file: "Bump.sol".into(), start: 300, end: 320, line: 15, column: 20 },
            }],
            features: vec![Feature {
                feature: "recursion".into(),
                span: Span { file: "Bump.sol".into(), start: 300, end: 320, line: 15, column: 20 },
                detail: "sum calls itself".into(),
                creation_only: false,
            }],
        }
        .into(),
        Kind::Pins => Pins {
            solidity_lean: GitPin {
                repository: "https://github.com/paradigmxyz/solidity-lean".into(),
                commit: "adbf49fa6d142c9e0c6e5c7ab43fe29c3de2424b".into(),
            },
            solar_verify: Some(BinaryPin {
                about: "the loop routes' spec exporter".into(),
                commit: "47fd25590".into(),
                sha256: sha(0xf4),
            }),
            solc: SolcPin { version: "0.8.35".into(), sha256: sha(0x35) },
            toolchain: ToolchainPin { name: "leanprover/lean4:v4.35.0".into(), digest: sha(0x95) },
            packages: vec![PackagePin { name: "mathlib".into(), rev: "v4.35.0".into() }],
        }
        .into(),
        Kind::AsmCert => AsmCert {
            stage: "Evm6.json".into(),
            stage_sha256: sha(0xf9),
            bytecode_sha256: sha(0xb9),
            route: AsmRoute::Contexts,
            cert: Cert {
                offsets: vec![0, 49],
                needs: vec![0, 0],
                top: Int::from(96),
                turned: vec![],
                costs: vec![31, 3],
                types: vec![vec![], vec![]],
                rets: vec![],
                env: false,
                reads: false,
                calls: false,
                creates: false,
            },
            maxs: vec![4, 2],
            knowns: None,
            ctxs: Some(vec![
                vec![solar_certify_schema::cert::Ctx {
                    need: 0,
                    max: 4,
                    types: vec![],
                    labs: vec![],
                    succ: vec![(1, 0)],
                    rets: vec![],
                }],
                vec![solar_certify_schema::cert::Ctx {
                    need: 0,
                    max: 2,
                    types: vec![Some(true)],
                    labs: vec![Some(vec![1])],
                    succ: vec![],
                    rets: vec![1],
                }],
            ]),
            frames: None,
            skipped: vec![],
            gas_bound: Some(Int::from(1502803)),
        }
        .into(),
        Kind::FixedFuel => FixedFuel {
            function: "Bump.bump".into(),
            selector: Some(0x6bb7b1d9),
            final_evm_ir: "Evm4.json".into(),
            header: 3,
            body: 12,
            exit: 9,
            entry: 20,
            fuel: 41,
            iterations: None,
            limit: Limit::Arg(0),
            max_item_cost: 22100,
            memory: Int::from(9),
            per_iteration_gas: Int::from(265200),
            exit_gas: Int::from(198909),
            gas: None,
            max_iterations: Int::from(69557906658187u64),
            verdict: FuelVerdict::Bounded,
            why: None,
        }
        .into(),
        Kind::LeanReport => LeanReport {
            module: "entry_f4f02513.Final".into(),
            tool: "check_final".into(),
            theorems: vec![TheoremResult {
                name: "Certified.entry_f4f02513.Final.final".into(),
                status: TheoremStatus::Checked,
                axioms: vec!["Classical.choice".into(), "Quot.sound".into(), "propext".into()],
                statement: Some("Certified.entry_f4f02513.Final.Statement".into()),
                why: None,
                error: None,
                class: None,
            }],
            probes: [("fresh".to_string(), serde_json::json!({ "bytes": 53 }))].into(),
        }
        .into(),
        Kind::ReplayReceipt => replay().into(),
        Kind::CertifyRequest => request(),
        Kind::BindingInventory => inventory().into(),
        Kind::BindingReport => binding_report(),
        Kind::LoopLeaves => {
            use solar_certify_schema::invariant::{Fact, Leaf, LoopLeaves, Out, Tree, WExpr};
            let k = || WExpr::Arg { i: 0 };
            LoopLeaves {
                function: Some("Bump.bump".into()),
                selector: 0x6bb7b1d9,
                nargs: 1,
                nhw: 1,
                cases: vec![vec![Fact { e: k(), b: true }]],
                entry: vec![Leaf { facts: vec![], out: Out::Back { words: vec![WExpr::Lit { n: Int::from(0) }] } }],
                iteration: vec![Leaf {
                    facts: vec![Fact { e: k(), b: false }],
                    out: Out::Exit { tree: Tree::Halt { ok: true, out: vec![], writes: vec![], logs: 0 } },
                }],
                tree: None,
                tree_source: Some("while source".into()),
                header: Some(solar_certify_schema::invariant::WhileHeader {
                    names: vec!["i".into()],
                    params: vec!["n".into()],
                    exit: None,
                    exits: vec![k(), WExpr::Lit { n: Int::from(0) }],
                    steps: vec![WExpr::Bin {
                        op: solar_certify_schema::invariant::BinOp::Add,
                        a: Box::new(k()),
                        b: Box::new(WExpr::Lit { n: Int::from(1) }),
                    }],
                    inits: vec![WExpr::Lit { n: Int::from(0) }],
                }),
            }
            .into()
        }
        Kind::BackendOutput => solar_certify_schema::request::BackendOutput {
            fork: "fusaka".into(),
            modules: vec![solar_certify_schema::request::BackendModule {
                name: "Backend.ModelSteps".into(),
                path: "backend/ModelSteps.lean".into(),
                sha256: sha(0x59),
            }],
        }
        .into(),
        Kind::LoopCandidate => {
            use solar_certify_schema::invariant::{CandidateSource, F, Invariant, LoopCandidate, WExpr};
            let k = || WExpr::Arg { i: 0 };
            LoopCandidate {
                function: "Bump.bump".into(),
                selector: 0x6bb7b1d9,
                source: CandidateSource::Annotation,
                source_invariant: Some(Invariant {
                    conjuncts: vec![F::Le { a: WExpr::Init { slot: Int::from(0) }, b: k() }],
                    measure: k(),
                }),
                invariant: Invariant {
                    conjuncts: vec![F::Or {
                        f: Box::new(F::Fact { e: WExpr::Caller, b: true }),
                        g: Box::new(F::Lt { a: WExpr::Lit { n: Int::from(1) }, b: k() }),
                    }],
                    measure: k(),
                },
            }
            .into()
        }
        Kind::LoopFuel => solar_certify_schema::cert::LoopFuel {
            function: "Bump.bump".into(),
            selector: Some(0x6bb7b1d9),
            final_evm_ir: "Evm4.json".into(),
            outcome: solar_certify_schema::cert::FuelOutcome::Bounded(solar_certify_schema::cert::FuelNumbers {
                header: 3,
                body: Int::from(12),
                exit: Int::from(9),
                entry: Int::from(20),
                fuel: "231584178474632390847141970017375815706539969331281128078915168015826259279871".parse().unwrap(),
                iterations: None,
                limit: Limit::Arg(0),
                max_item_cost: Int::from(22100),
                memory: Int::from(9),
                per_iteration_gas: Int::from(265200),
                exit_gas: Int::from(198909),
                gas: None,
                max_iterations: Int::from(69557906658187u64),
            }),
        }
        .into(),
        Kind::SolcAst => solar_certify_schema::source::SolcAst {
            source: SourceFile { path: "Entry.sol".into(), sha256: sha(0xf4) },
            solc: SolcPin { version: "0.8.35".into(), sha256: sha(0x35) },
            ast: serde_json::json!({ "absolutePath": "Entry.sol", "nodeType": "SourceUnit", "nodes": [] }),
        }
        .into(),
        Kind::Admission => admission().into(),
        Kind::Verdict => Verdict {
            status: Status::Blocked,
            tier: None,
            name: "reentrancy".into(),
            contract: Some("Vault".into()),
            theorem: None,
            statement: None,
            blocked: vec![Blocked {
                feature: "external call".into(),
                count: 2,
                first: "function withdraw".into(),
                detail: "a low-level call".into(),
            }],
            record: Some("runs/reentrancy/record.json".into()),
            line: "BLOCKED: external call (2x, first function withdraw: a low-level call)".into(),
            exit: 3,
        }
        .into(),
        Kind::Record => Record {
            name: "entry_f4f02513".into(),
            contract: "Entry".into(),
            status: Status::Certified,
            statuses: [
                ("strongest".to_string(), serde_json::json!(true)),
                ("provenance".to_string(), serde_json::json!("clean")),
            ]
            .into(),
            end_to_end_statement: [(
                "Certified.entry_f4f02513.Final.final".to_string(),
                Some("Certified.entry_f4f02513.Final.Statement".to_string()),
            )]
            .into(),
            replay: Some(replay()),
            stage_manifest_sha256: Some(sha(0x5a)),
            caveats: vec![],
            rest: [("requested_tier".to_string(), serde_json::json!("certified"))].into(),
        }
        .into(),
        Kind::RunManifest => RunManifest {
            code: Code {
                commit: "43f3cbb9da114a05fba1ce93bf913514a50d644a".into(),
                clean: true,
                solidity_lean: "adbf49fa6d142c9e0c6e5c7ab43fe29c3de2424b".into(),
                about: "Entry receipt".into(),
            },
            command: ["solar-certify", "run", "Entry.sol", "--tier", "certified"]
                .map(String::from)
                .to_vec(),
            env: [("LEAN_MEMORY".to_string(), "6000".to_string())].into(),
            options: ["-Ogas", "--evm-version", "osaka"].map(String::from).to_vec(),
            source: "Entry.sol".into(),
            verdict: verdict(),
            record_sha256: sha(0x59),
            hashes: Hashes {
                source_sha256: sha(0xf4),
                runtime_hex: RUNTIME.parse::<Hex>().unwrap(),
                runtime_sha256: sha(0xb9),
                compiler: "0.8.39+commit.43f3cbb9.solar.0.3.1-dev".into(),
                solar_sha256: sha(0xc3),
                stage_manifest_sha256: sha(0x5a),
                exports: [("Stage0.json".to_string(), sha(0xaf))].into(),
            },
            replay: Some(replay()),
            negatives: vec!["entry_f4f02513 negative tests: all 7 passed".into()],
            admission: vec![admission()],
            receipts: [("record.json".to_string(), sha(0x59))].into(),
        }
        .into(),
    }
}

fn request() -> Document {
    let doc = |kind: Kind, path: &str, byte: u8| DocumentRef {
        kind,
        path: path.into(),
        sha256: sha(byte),
    };
    CertifyRequest {
        name: "entry_f4f02513".into(),
        contract: "Entry".into(),
        module: "Certified.entry_f4f02513".into(),
        tier: Tier::Certified,
        source: SourceFile { path: "entry_f4f02513.sol".into(), sha256: sha(0xf4) },
        documents: vec![
            doc(Kind::StageManifest, "gen/Entry/stages.json", 0x5a),
            doc(Kind::Interface, "interface.json", 0x1f),
            doc(Kind::SourceFacts, "source_facts.json", 0x5f),
            doc(Kind::SpecExport, "spec.json", 0x5e),
            doc(Kind::Pins, "pins.json", 0x91),
            doc(Kind::AsmCert, "asm_cert.json", 0xac),
        ],
        constructor_args: vec![],
        lean: LeanOptions { heartbeats: 2000000, max_rec_depth: None },
        report: "report.json".into(),
        succeeds_witness: Some(SucceedsWitness {
            function: "Entry.echo".into(),
            selector: 0x8f51edf8,
            arity: 2,
            args: vec![Int::from(1), Int::from(0)],
            value: Int::from(0),
        }),
        routes: vec![FunctionRoute {
            function: "Entry.echo".into(),
            selector: 0x8f51edf8,
            route: Route::Generic,
        }],
        any_caller: true,
        constructor_widths: vec![],
        negative: Some(Negative {
            id: "stage-opcode".into(),
            expected_class: "stage mismatch".into(),
        }),
    }
    .into()
}

fn inventory() -> BindingInventory {
    BindingInventory {
        bases: vec![Base {
            repository: "paradigmxyz/solar".into(),
            commit: "8d46e55f956c50288be4252a8e7504602af2b0cc".into(),
        }],
        allowed_patches: vec![AllowedPatch {
            repository: "paradigmxyz/solar".into(),
            commit: "a436072d53c8d2e3c71d6f535911b01b3b1898cc".into(),
            title: "feat(certify-schema): add the versioned certification interchange schema"
                .into(),
        }],
        compiler: ExpectedCompiler {
            commit: "8d46e55f956c50288be4252a8e7504602af2b0cc".into(),
            binary_sha256: None,
        },
        jobs: vec![
            Job {
                id: "counter".into(),
                source: "Counter.sol".into(),
                source_sha256: sha(0xc0),
                input: InputKind::Sol,
                contract: "Counter".into(),
                options: ["-Ogas", "--evm-version", "osaka"].map(String::from).to_vec(),
                expect: Expect::Compiles,
                source_closure_sha256: Some(sha(0xc5)),
                sources: vec![SourceFile { path: "Counter.sol".into(), sha256: sha(0xc0) }],
            },
            Job {
                id: "unsupported".into(),
                source: "Unsupported.mir".into(),
                source_sha256: sha(0xc1),
                input: InputKind::Mir,
                contract: "Unsupported".into(),
                options: vec![],
                expect: Expect::Fails,
                source_closure_sha256: None,
                sources: vec![SourceFile { path: "Unsupported.mir".into(), sha256: sha(0xc1) }],
            },
        ],
        pairs: vec![Pair {
            id: "counter-dce-1".into(),
            job: "counter".into(),
            pass: "dce".into(),
            pass_run: 1,
            previous: "Mir2.json".into(),
            file: "Mir3.json".into(),
            module: "Bind.Counter.Dce1".into(),
            theorem: "Bind.Counter.Dce1.binds".into(),
        }],
    }
}

fn binding_report() -> Document {
    BindingReport {
        inventory_sha256: sha(0x1e),
        bases: inventory().bases,
        allowed_patches: inventory().allowed_patches,
        admission: vec![admission()],
        jobs: vec![
            JobResult {
                job: "counter".into(),
                exit: 0,
                fresh_output: true,
                chain: Some(DigestChain {
                    compiler_commit: "8d46e55f956c50288be4252a8e7504602af2b0cc".into(),
                    compiler_sha256: sha(0xc3),
                    compiler_tree_clean: true,
                    source_sha256: sha(0xc0),
                    options_sha256: sha(0x0b),
                    stage_manifest_sha256: sha(0x5a),
                    stages: vec![StageDigest { file: "Mir3.json".into(), sha256: sha(0x33) }],
                    runtime_sha256: sha(0xb9),
                    sources: vec![SourceFile { path: "Counter.sol".into(), sha256: sha(0xc0) }],
                    remappings: vec![],
                    source_closure_sha256: Some(sha(0xc5)),
                }),
                leftovers: vec![],
                outcome: Outcome::Pass,
                why: vec![],
            },
            JobResult {
                job: "unsupported".into(),
                exit: 1,
                fresh_output: true,
                chain: None,
                leftovers: vec![],
                outcome: Outcome::Pass,
                why: vec![],
            },
        ],
        pairs: vec![PairResult {
            pair: "counter-dce-1".into(),
            previous_sha256: Some(sha(0x32)),
            file_sha256: Some(sha(0x33)),
            imports: vec![ImportDigest { path: "gen/Counter/Mir3.json".into(), sha256: sha(0x33) }],
            fresh_imports: true,
            lean_report_sha256: Some(sha(0x1a)),
            outcome: Outcome::Pass,
            why: vec![],
        }],
        controls: vec![ControlResult {
            control: "substituted-import".into(),
            edit: "Mir3.json replaced by another job's Mir3.json after the inventory".into(),
            refused: true,
            why: vec![
                "counter-dce-1: imported gen/Counter/Mir3.json differs from the export".into(),
            ],
        }],
        ok: true,
        exit: 0,
        why: vec![],
    }
    .into()
}

/// An EVM IR stage, to cover its constructors.
pub(crate) fn evm_stage() -> Document {
    Stage {
        contract: "Entry".into(),
        index: 6,
        pass: "legalize-revert".into(),
        program: Program::Evm(evm::Program {
            blocks: vec![
                evm::Block {
                    label: 0,
                    instrs: vec![
                        Instr::Effect { effect: Effect::Callvalue, arity: 0 },
                        Instr::Jumpi { target: 1 },
                        push(0),
                        Instr::Op { op: MemoryOp::Stack { op: Op::Dup { index: 0 } } },
                        Instr::Op { op: MemoryOp::Load },
                        Instr::Ret,
                    ],
                },
                evm::Block { label: 49, instrs: vec![push(0), push(0), Instr::Revert] },
            ],
        }),
    }
    .into()
}
