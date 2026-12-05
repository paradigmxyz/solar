use crate::{
    diagnostics::DiagnosticOwner,
    process::{self, ProcessError},
    workspace::{Workspace, WorkspaceKind, index_policy::IndexingCancellation},
};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tokio::{process::Command, runtime::Builder, time};
use tracing::warn;

const FORGE_LINT_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub(crate) struct FlycheckConfig {
    pub(crate) id: String,
    pub(crate) command: PathBuf,
    pub(crate) args: Vec<String>,
    pub(crate) cwd: PathBuf,
    pub(crate) workspace_root: PathBuf,
    pub(super) output: FlycheckOutput,
}

impl FlycheckConfig {
    pub(crate) fn applies_to(&self, path: &Path) -> bool {
        path.starts_with(&self.workspace_root)
    }

    pub(crate) fn owner(&self) -> DiagnosticOwner {
        DiagnosticOwner::Flycheck { id: self.id.clone(), workspace: self.workspace_root.clone() }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FlycheckInitializationOptions {
    flychecks: Option<Vec<FlycheckTemplate>>,
}

impl FlycheckInitializationOptions {
    pub(crate) fn from_json(value: Option<serde_json::Value>) -> Self {
        value.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default()
    }

    pub(crate) fn configs(
        &self,
        workspaces: &[Workspace],
        forge_path: &Path,
        selected_profile: Option<&str>,
        cancellation: &IndexingCancellation,
    ) -> Vec<FlycheckConfig> {
        match &self.flychecks {
            Some(templates) => expand_templates(templates, workspaces),
            None => default_flychecks(
                workspaces,
                forge_path.to_path_buf(),
                selected_profile,
                cancellation,
            ),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FlycheckTemplate {
    id: String,
    command: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<PathBuf>,
    #[serde(default)]
    output: FlycheckOutput,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum FlycheckOutput {
    #[default]
    SolcJson,
    ForgeLintJson,
}

fn expand_templates(
    templates: &[FlycheckTemplate],
    workspaces: &[Workspace],
) -> Vec<FlycheckConfig> {
    workspaces
        .iter()
        .filter_map(workspace_root)
        .flat_map(|workspace_root| {
            templates.iter().map(move |template| {
                let cwd = template
                    .cwd
                    .as_ref()
                    .map_or_else(|| workspace_root.clone(), |cwd| workspace_root.join(cwd));
                FlycheckConfig {
                    id: template.id.clone(),
                    command: template.command.clone(),
                    args: template.args.clone(),
                    cwd,
                    workspace_root: workspace_root.clone(),
                    output: template.output,
                }
            })
        })
        .collect()
}

fn default_flychecks(
    workspaces: &[Workspace],
    forge_path: PathBuf,
    selected_profile: Option<&str>,
    cancellation: &IndexingCancellation,
) -> Vec<FlycheckConfig> {
    workspaces
        .iter()
        .filter(|workspace| workspace.kind() == WorkspaceKind::Foundry)
        .filter_map(workspace_root)
        .filter(|root| forge_lint_available(&forge_path, root, cancellation))
        .map(|workspace_root| FlycheckConfig {
            id: "forge-lint".into(),
            command: forge_path.clone(),
            args: forge_lint_args(selected_profile),
            cwd: workspace_root.clone(),
            workspace_root,
            output: FlycheckOutput::ForgeLintJson,
        })
        .collect()
}

fn workspace_root(workspace: &Workspace) -> Option<PathBuf> {
    workspace.compile_opts().base_path.clone()
}

fn forge_lint_args(selected_profile: Option<&str>) -> Vec<String> {
    let mut args = vec!["lint".into(), "--json".into()];
    if let Some(profile) = selected_profile {
        args.extend(["--profile".into(), profile.into()]);
    }
    args
}

/// Blocks for up to [`FORGE_LINT_PROBE_TIMEOUT`], so call it only off the main loop.
fn forge_lint_available(command: &Path, cwd: &Path, cancellation: &IndexingCancellation) -> bool {
    if cancellation.is_cancelled() {
        return false;
    }
    let mut probe = Command::new(command);
    probe.args(["lint", "--help"]).current_dir(cwd);
    // Discovery is synchronous and may run on a thread that is already inside a runtime, which
    // cannot block on another future, so drive the probe on its own thread.
    let output = thread::scope(|scope| {
        let worker = thread::Builder::new().spawn_scoped(scope, || {
            let runtime = Builder::new_current_thread().enable_all().build().ok()?;
            // Discovery cancellation is a plain flag, so check it periodically.
            let cancelled = async {
                while !cancellation.is_cancelled() {
                    time::sleep(Duration::from_millis(50)).await;
                }
            };
            // Only the exit status matters, and a descendant holding the output pipes must not
            // delay it.
            Some(runtime.block_on(process::output(
                &mut probe,
                None,
                false,
                FORGE_LINT_PROBE_TIMEOUT,
                cancelled,
            )))
        });
        worker.ok()?.join().ok()?
    });
    match output {
        Some(Ok(output)) => output.status.success(),
        Some(Err(ProcessError::Timeout)) => {
            warn!(
                ?command,
                ?cwd,
                "`forge lint --help` did not finish in time; skipping the default flycheck"
            );
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestProject;

    #[cfg(unix)]
    use crate::{formatter::tests::write_executable, test_support::assert_process_stopped};
    #[cfg(unix)]
    use std::time::Instant;

    #[test]
    fn configured_flychecks_expand_per_workspace_and_replace_default_detection() {
        let project = TestProject::from_fixture(
            r#"
            //- /foundry.toml
            [profile.default]
            src = "src"
            "#,
        );
        let config = project.config();
        let template = FlycheckTemplate {
            id: "custom".into(),
            command: "custom-lint".into(),
            args: vec!["--json".into()],
            cwd: Some("tools".into()),
            output: FlycheckOutput::SolcJson,
        };
        let configs = |flychecks| {
            FlycheckInitializationOptions { flychecks }.configs(
                config.workspaces(),
                Path::new("forge"),
                None,
                &IndexingCancellation::default(),
            )
        };

        let [config] = configs(Some(vec![template])).try_into().unwrap();
        assert_eq!(config.id, "custom");
        assert_eq!(config.command, PathBuf::from("custom-lint"));
        assert_eq!(config.args, ["--json"]);
        assert_eq!(config.cwd, project.path("/tools"));
        assert_eq!(config.workspace_root, project.root());
        assert!(configs(Some(Vec::new())).is_empty());
        assert_eq!(forge_lint_args(None), ["lint", "--json"]);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn cancelled_discovery_stops_the_forge_lint_probe() {
        let project = TestProject::new();
        let forge = write_executable(
            &project,
            "/fake-forge",
            "#!/bin/sh\nprintf '%s' \"$$\" > \"$0.pid.tmp\"\nmv \"$0.pid.tmp\" \"$0.pid\"\nexec sleep 60\n",
        );
        let pid_path = project.path("/fake-forge.pid");
        let cancellation = IndexingCancellation::default();
        let start = Instant::now();

        let available = thread::scope(|scope| {
            scope.spawn(|| {
                while !pid_path.exists() {
                    thread::sleep(Duration::from_millis(10));
                }
                cancellation.cancel();
            });
            forge_lint_available(&forge, project.root(), &cancellation)
        });

        assert!(!available);
        assert!(start.elapsed() < FORGE_LINT_PROBE_TIMEOUT);
        assert_process_stopped(project.read_file("/fake-forge.pid").parse().unwrap()).await;
    }

    #[cfg(unix)]
    #[test]
    fn forge_lint_probe_ignores_descendants_holding_output_open() {
        let project = TestProject::new();
        let forge = write_executable(&project, "/fake-forge", "#!/bin/sh\nsleep 12 &\nexit 0\n");
        let start = Instant::now();

        let available = forge_lint_available(&forge, project.root(), &Default::default());

        assert!(available);
        assert!(start.elapsed() < FORGE_LINT_PROBE_TIMEOUT);
    }
}
