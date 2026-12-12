//! Translation validation at MIR and EVM IR pass boundaries.
//!
//! Compare the serialized modules even for passes that do not report all their edits. A fresh
//! directory per changed pair isolates concurrent jobs and repeated passes. Successful checks
//! remove their snapshots. Other outcomes retain both inputs and the checker response for replay.

use solar_interface::{
    Result,
    source_map::{FileLoader, RealFileLoader},
};
use solar_sema::Gcx;
use std::{
    env,
    fmt::Display,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

mod evm;
pub(crate) mod indexed;
mod mir;
pub(crate) use evm::EvmSnapshot;
pub(crate) use mir::MirSnapshot;

struct Snapshot<'a> {
    directory: &'a Path,
    before: String,
    captured: Mutex<Option<PathBuf>>,
}

struct Region {
    kind: &'static str,
    name: String,
    height: Option<usize>,
}

enum Projection<'a> {
    Region(Option<&'a Region>, Option<&'a str>),
    World(&'a Path),
}

impl<'a> Snapshot<'a> {
    fn capture(gcx: Gcx<'a>, cached: bool, text: impl Display) -> Option<Self> {
        let directory = gcx.sess.opts.unstable.solar_tv.as_deref()?;
        (!cached).then(|| Self { directory, before: text.to_string(), captured: Mutex::new(None) })
    }

    fn check(
        &self,
        gcx: Gcx<'_>,
        layer: &str,
        pass: &str,
        module: impl Display,
        text: impl Display,
        (region, rejection): (Option<&Region>, Option<&str>),
    ) -> Result<bool> {
        self.check_pair(gcx, layer, pass, module, text, Projection::Region(region, rejection))
    }

    fn check_world(
        &self,
        gcx: Gcx<'_>,
        layer: &str,
        pass: &str,
        module: impl Display,
        text: impl Display,
    ) -> Option<Result<bool>> {
        if gcx.sess.opts.unstable.solar_tv_capture {
            return None;
        }
        let fixture = env::var_os("SOLAR_TV_WORLD")?;
        Some(self.check_pair(
            gcx,
            layer,
            pass,
            module,
            text,
            Projection::World(Path::new(&fixture)),
        ))
    }

    fn check_pair(
        &self,
        gcx: Gcx<'_>,
        layer: &str,
        pass: &str,
        module: impl Display,
        text: impl Display,
        projection: Projection<'_>,
    ) -> Result<bool> {
        let after = text.to_string();
        if self.before == after {
            return Ok(false);
        }
        let (region, rejection, world) = match projection {
            Projection::Region(region, rejection) => (region, rejection, None),
            Projection::World(fixture) => (None, None, Some(fixture)),
        };
        let entry = region.is_some_and(|r| r.kind == "entry");
        let schedule = region.is_some_and(|r| r.kind == "stack-schedule");
        let rooted_inline = layer == "mir"
            && pass == "inline"
            && region.is_none()
            && rejection == Some("function was removed or its identity changed");
        let gas_policy =
            (layer == "evmir" || world.is_some()).then(|| env::var_os("SOLAR_TV_GAS")).flatten();
        let mut context = format!("solar-tv: {layer} pass `{pass}` on `{module}`");
        if world.is_some() {
            context.push_str(" under the supplied world");
        } else if entry {
            context.push_str(" at physical entry");
        } else if let Some(region) = region {
            context.push_str(&format!(" {} `{}`", region.kind, region.name));
        }
        if let Some(policy) = &gas_policy {
            context.push_str(&format!(
                " [gas={}, evm={}]",
                policy.to_string_lossy(),
                gcx.sess.opts.evm_version
            ));
        }
        let io_error = |error: io::Error| {
            gcx.dcx()
                .err(format!(
                    "{context}: could not save audit in `{}`: {error}",
                    self.directory.display()
                ))
                .emit()
        };
        fs::create_dir_all(self.directory).map_err(io_error)?;
        let debug_reverts = matches!(pass, "lower-dispatch" | "lower-checks")
            && gcx.sess.opts.revert_strings.is_debug();
        if gcx.sess.opts.unstable.solar_tv_capture {
            let mut record = serde_json::json!({
                "version": 1, "status": "captured", "layer": layer,
                "pass": pass, "module": module.to_string(), "target": gcx.sess.opts.evm_version.to_string(),
                "rejection": rejection,
                "region": region.map(|r| serde_json::json!({
                    "kind": r.kind, "name": r.name, "stack_height": r.height,
                })),
                "whole_pass": false,
            });
            if debug_reverts {
                record["debug_reverts"] = true.into();
            }
            return self.capture_pair(layer, &after, &record).map(|()| false).map_err(io_error);
        }
        // Capture keeps the original selection and rejection for stable corpus sampling.
        // Universal prefix and terminal-region proofs need no guessed stack height.
        // Deleted functions require rooted function-table correspondence. Unused type
        // declarations, phase advances, materialized dispatch and the private allocation and
        // revert helpers have module certificates.
        // Other rejected regions retain their original boundary restrictions.
        let prefix = layer == "evmir"
            && gas_policy.is_none()
            && region.is_some_and(|r| r.kind == "window")
            && rejection == Some("incoming EVM stack height is unknown");
        let universal_region = layer == "evmir"
            && gas_policy.is_none()
            && region.is_some_and(|r| r.kind == "region")
            && rejection == Some("incoming EVM stack height is unknown");
        let added_private_helper =
            matches!(pass, "lower-checks" | "lower-alloc" | "lower-builtins")
                && rejection == Some("functions were added; interprocedural edits are not modeled");
        // The module checker takes the explicit revert mode, even for a function-local edit.
        let prune = layer == "mir"
            && (debug_reverts
                || added_private_helper
                || matches!(
                    rejection,
                    Some("function was removed or its identity changed")
                        | Some("shared MIR declarations or phase changed; no function-local claim")
                        | Some("runtime dispatch was materialized")
                ));
        let rejection = if debug_reverts && world.is_some() {
            Some("explicit-world pass auditing does not bind debug revert strings")
        } else if prefix || universal_region || prune {
            None
        } else {
            rejection
        };
        let pair = tempfile::Builder::new()
            .prefix(&format!("{layer}-"))
            .tempdir_in(std::path::absolute(self.directory).map_err(io_error)?)
            .map_err(io_error)?;
        let before_path = pair.path().join(format!("before.{layer}"));
        let after_path = pair.path().join(format!("after.{layer}"));
        fs::write(&before_path, &self.before).map_err(io_error)?;
        fs::write(&after_path, after).map_err(io_error)?;

        // Reparse using this compiler. Embedders can supply the compiler binary through SOLAR.
        // The validator runs the child's "none" pipeline without forwarding the audit flag.
        let output = if rejection.is_some() {
            Err(io::Error::other("unsupported region"))
        } else {
            env::var_os("SOLAR")
                .map(Ok)
                .unwrap_or_else(|| env::current_exe().map(Into::into))
                .and_then(|solar| {
                    let mut command =
                        Command::new(env::var_os("SOLAR_TV").unwrap_or_else(|| "solar-tv".into()));
                    command.arg(layer).arg(before_path).arg(after_path).arg("--solar").arg(solar);
                    command.arg("--report").arg(pair.path().join("result.json"));
                    command.arg("--evm-version").arg(gcx.sess.opts.evm_version.to_string());
                    if let Some(fixture) = world {
                        command.arg("--world").arg(std::path::absolute(fixture)?);
                    } else if entry {
                        command.arg("--entry-trace");
                        if matches!(
                            pass,
                            "cfg-simplify-early" | "terminal-dedup" | "inline-returns"
                        ) {
                            command.args(["--timeout", "120"]);
                        }
                    } else if prune {
                        command.arg("--prune");
                        if debug_reverts {
                            command.arg("--debug-reverts");
                        }
                    } else if let Some(region) = region {
                        if schedule {
                            command.args(["--timeout", "120"]);
                        }
                        command
                            .arg(if prefix {
                                "--prefix".into()
                            } else {
                                format!("--{}", region.kind)
                            })
                            .arg(&region.name);
                        if let Some(height) = region.height {
                            command.arg("--stack-height").arg(height.to_string());
                        }
                    }
                    if gas_policy.is_none() {
                        // Preserve the gas-independent mode for unpriced checks.
                        command.env_remove("SOLAR_TV_GAS");
                    }
                    command.output()
                })
        };
        let mut record = None;
        let (outcome, details, diagnostic) = if let Some(reason) = rejection {
            ("unsupported", reason.to_owned(), reason.to_owned())
        } else {
            match output {
                Ok(output) => {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    // The checker writes a real artifact, outside virtual Solidity sources.
                    let parsed = RealFileLoader
                        .load_file(&pair.path().join("result.json"))
                        .map_err(|error| error.to_string())
                        .and_then(|text| {
                            serde_json::from_str::<serde_json::Value>(&text)
                                .map_err(|error| error.to_string())
                        })
                        .and_then(|value| {
                            if value.is_object() {
                                Ok(value)
                            } else {
                                Err("audit report must be an object".into())
                            }
                        });
                    let outcome = match (&parsed, output.status.code()) {
                        (Ok(value), code) if value["version"] == 1 => {
                            match (value["status"].as_str(), code) {
                                (Some("verified"), Some(0)) if stdout.trim() == "verified" => {
                                    "verified"
                                }
                                (Some("counterexample"), Some(1))
                                    if stdout.lines().next() == Some("counterexample") =>
                                {
                                    "counterexample"
                                }
                                (Some("unsupported"), Some(2)) => "unsupported",
                                (Some("timeout"), Some(2)) => "timeout",
                                (Some("inconclusive"), Some(2)) => "inconclusive",
                                _ => "checker failed",
                            }
                        }
                        _ => "checker failed",
                    };
                    let mut details = format!("status: {}\n{stdout}{stderr}", output.status);
                    match parsed {
                        Ok(value) => record = Some(value),
                        Err(error) => details
                            .push_str(&format!("\nmissing or invalid audit report: {error}\n")),
                    }
                    let diagnostic = match outcome {
                        "counterexample" => stdout
                            .strip_prefix("counterexample\n")
                            .unwrap_or(&stdout)
                            .trim()
                            .to_owned(),
                        "unsupported" | "timeout" | "inconclusive" => stderr
                            .strip_prefix("inconclusive: ")
                            .unwrap_or(&stderr)
                            .trim()
                            .to_owned(),
                        _ => details.clone(),
                    };
                    (outcome, details, diagnostic)
                }
                Err(error) => {
                    let details = format!("could not run solar-tv: {error}");
                    ("checker failed", details.clone(), details)
                }
            }
        };
        let inconclusive = matches!(outcome, "unsupported" | "timeout" | "inconclusive");
        if (entry || rooted_inline || schedule) && inconclusive {
            // The regional checks will report their own results and retain replay pairs.
            return Ok(false);
        }
        let mut record = record.unwrap_or_else(|| serde_json::json!({"version": 1}));
        record["context"] = serde_json::Value::String(context.clone());
        record["layer"] = layer.into();
        record["target"] = gcx.sess.opts.evm_version.to_string().into();
        record["whole_pass"] = false.into();
        if let Some(reason) = rejection {
            record["diagnostic"] = reason.into();
        }
        if let Some(region) = region
            && !entry
            && !prune
            && !schedule
        {
            if !record["region"].is_object() {
                record["region"] = serde_json::json!({});
            }
            record["region"]["kind"] = region.kind.into();
            record["region"]["name"] = region.name.clone().into();
            record["region"]["stack_height"] = region.height.into();
        }
        record["status"] = serde_json::Value::String(
            if outcome == "checker failed" { "error" } else { outcome }.into(),
        );
        if outcome == "verified" {
            archive_record(self.directory, &record).map_err(io_error)?;
            eprintln!("{context}: verified");
            return Ok(true);
        }
        let path = pair.keep();
        let message = format!("{context}: {outcome}");
        fs::write(path.join("result.txt"), format!("{message}\n{details}\n")).map_err(io_error)?;
        record["pair"] = serde_json::Value::String(path.display().to_string());
        let json =
            serde_json::to_vec_pretty(&record).map_err(io::Error::other).map_err(io_error)?;
        fs::write(path.join("result.json"), json).map_err(io_error)?;
        archive_record(self.directory, &record).map_err(io_error)?;
        let saved = format!("pair and checker output saved in `{}`", path.display());
        if inconclusive {
            gcx.dcx().warn(message).note(diagnostic).note(saved).emit();
            Ok(false)
        } else {
            Err(gcx.dcx().err(message).note(diagnostic).note(saved).emit())
        }
    }
}

impl Snapshot<'_> {
    /// Store module text once per pass, with an explicit unchecked region stream.
    /// Captures are not audit successes and never enter verification totals.
    fn capture_pair(&self, layer: &str, after: &str, record: &serde_json::Value) -> io::Result<()> {
        let mut captured = self.captured.lock().unwrap();
        if captured.is_none() {
            let root = self.directory.join("captures");
            fs::create_dir_all(&root)?;
            let pair = tempfile::Builder::new().prefix(layer).tempdir_in(root)?;
            fs::write(pair.path().join(format!("before.{layer}")), &self.before)?;
            fs::write(pair.path().join(format!("after.{layer}")), after)?;
            *captured = Some(pair.keep());
        }
        let path = captured.as_ref().expect("captured pair initialized");
        let mut file =
            fs::OpenOptions::new().create(true).append(true).open(path.join("regions.jsonl"))?;
        serde_json::to_writer(&mut file, record)?;
        file.write_all(b"\n")
    }
}

fn archive_record(directory: &Path, record: &serde_json::Value) -> io::Result<()> {
    let directory = directory.join("audits");
    fs::create_dir_all(&directory)?;
    let mut file =
        tempfile::Builder::new().prefix("check-").suffix(".tmp").tempfile_in(directory)?;
    serde_json::to_writer_pretty(&mut file, record).map_err(io::Error::other)?;
    file.write_all(b"\n")?;
    let path = file.path().with_extension("json");
    file.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}
