use crate::{
    LaunchConfig, flycheck,
    global_state::GlobalState,
    test_support::{TestProject, request_params, with_capabilities, with_options},
};
use async_lsp::ClientSocket;
use lsp_types::{CodeActionOrCommand, Position};
use serde_json::json;
use solar_interface::{
    BytePos, ColorChoice, Span,
    diagnostics::{Applicability, Diag, DiagCtxt, JsonEmitter, Level},
    source_map::{FileName, SourceMap},
};
use std::{io, path::Path, sync::Arc, time::Duration};
use tokio::sync::oneshot;

#[cfg(unix)]
use crate::{formatter::tests::write_executable, workspace::index_policy::IndexingCancellation};

const FIXTURE: &str = r#"
//- /foundry.toml
[profile.default]
src = "src"

//- /src/Test.sol
contract Test { function run() public view {} }
"#;
const FAKE_FLYCHECK_TEST: &str = "flycheck_tests::fake_json_emitter";

#[tokio::test(flavor = "current_thread")]
async fn default_forge_flycheck_uses_selected_profile() {
    let project = TestProject::from_fixture(FIXTURE);
    // Libtest accepts `lint --help`, providing a portable successful capability probe.
    let forge = std::env::current_exe().unwrap();

    let mut state = GlobalState::new(ClientSocket::new_closed()).with_launch_config(
        LaunchConfig::default().with_default_forge_path(&forge).with_selected_profile("custom"),
    );
    state.on_initialize(project.initialize_params()).await.unwrap();
    let _ = Arc::make_mut(&mut state.config).rediscover_workspaces();
    let source = project.path("/src/Test.sol");
    let [flycheck] = state.config.flychecks_for_path(&source).try_into().unwrap();
    assert_eq!(flycheck.command, forge);
    assert_eq!(flycheck.args, ["lint", "--json", "--profile", "custom"]);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn forge_lint_probe_runs_during_discovery() {
    let project = TestProject::from_fixture(FIXTURE);
    let forge = write_executable(&project, "/fake-forge", "#!/bin/sh\nprintf x >> \"$0.probes\"\n");
    let mut state = GlobalState::new(ClientSocket::new_closed())
        .with_launch_config(LaunchConfig::default().with_default_forge_path(&forge));
    state.on_initialize(project.initialize_params()).await.unwrap();

    // Discovery runs on a blocking worker; applying its result runs on the main loop and must
    // not run `forge` again.
    let discovery = state.config.discover_workspaces(&IndexingCancellation::default()).unwrap();
    assert_eq!(project.read_file("/fake-forge.probes"), "x");
    let _ = Arc::make_mut(&mut state.config).apply_workspace_discovery(discovery);
    assert_eq!(project.read_file("/fake-forge.probes"), "x");
    let source = project.path("/src/Test.sol");
    let [flycheck] = state.config.flychecks_for_path(&source).try_into().unwrap();
    assert_eq!(flycheck.command, forge);
}

#[tokio::test(flavor = "current_thread")]
async fn json_emitter_alternatives_become_separate_flycheck_code_actions() {
    let project = TestProject::from_fixture(FIXTURE);
    let path = project.path("/src/Test.sol");
    let uri = project.uri("/src/Test.sol");

    let quick_fix = json!({ "codeActionKind": { "valueSet": ["quickfix"] } });
    let capabilities = json!({ "textDocument": {
        "codeAction": { "codeActionLiteralSupport": quick_fix },
        "publishDiagnostics": { "dataSupport": true },
    } });
    let params = with_capabilities(project.initialize_params(), capabilities);
    let params = with_options(
        params,
        json!({
            "flychecks": [{
                "id": "json-emitter-contract",
                "command": std::env::current_exe().unwrap(),
                "args": [
                    "--ignored", "--exact", FAKE_FLYCHECK_TEST, "--no-capture", "--color", "never"
                ],
                "output": "forge-lint-json"
            }]
        }),
    );

    let mut state = GlobalState::new(ClientSocket::new_closed());
    state.on_initialize(params).await.unwrap();
    let _ = Arc::make_mut(&mut state.config).rediscover_workspaces();
    let [flycheck] = state.config.flychecks_for_path(&path).try_into().unwrap();
    let (_cancel, cancelled) = oneshot::channel();
    let diagnostics = flycheck::run(flycheck, Duration::from_secs(30), cancelled, vec![path])
        .await
        .unwrap()
        .diagnostics;
    let [diagnostic] = diagnostics[&uri].as_slice() else {
        panic!("expected one flycheck diagnostic, got {diagnostics:#?}");
    };
    let context = json!({ "range": diagnostic.range, "context": { "diagnostics": [diagnostic] } });
    let request = request_params(&uri, Position::default(), context);
    state.replace_diagnostics_for_test(diagnostics);

    let actions = crate::handlers::code_actions(&mut state, request).await.unwrap().unwrap();

    let replacements = actions
        .iter()
        .map(|action| {
            let CodeActionOrCommand::CodeAction(action) = action else {
                panic!("expected code action, got {action:#?}");
            };
            assert_eq!(action.title, "consider changing visibility and mutability");
            action.edit.as_ref().unwrap().changes.as_ref().unwrap()[&uri]
                .iter()
                .map(|edit| edit.new_text.as_str())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(replacements, [["external", "pure"], ["internal", "payable"]]);
}

#[test]
#[ignore = "subprocess helper"]
fn fake_json_emitter() {
    let source_map = Arc::new(SourceMap::empty());
    let source = source_map.file_loader().load_file(Path::new("src/Test.sol")).unwrap();
    let file = source_map.new_source_file(FileName::real("src/Test.sol"), source.clone()).unwrap();
    let span = |needle: &str| {
        let start = source.find(needle).unwrap();
        Span::new(
            file.start_pos + BytePos::from_usize(start),
            file.start_pos + BytePos::from_usize(start + needle.len()),
        )
    };
    let public = span("public");
    let view = span("view");
    let mut diagnostic = Diag::new(Level::Warning, "inefficient visibility and mutability");
    diagnostic.span(public).multipart_suggestions(
        "consider changing visibility and mutability",
        [
            vec![(public, "external".into()), (view, "pure".into())],
            vec![(public, "internal".into()), (view, "payable".into())],
        ],
        Applicability::MaybeIncorrect,
    );

    let emitter =
        JsonEmitter::new(Box::new(io::stderr()), source_map, ColorChoice::Never).rustc_like(true);
    DiagCtxt::new(Box::new(emitter)).emit_diagnostic(diagnostic).unwrap();
}
