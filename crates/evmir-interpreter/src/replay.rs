//! Scheduled EVM IR windows and regions with explicit live-in state.
//!
//! Windows stop at the first outgoing transfer; regions follow the existing interpreter's
//! blocks until a terminal outcome. Gas replay uses opcode-table prices and memory growth; calls,
//! storage and other dynamic gas schedules remain unsupported. Transaction execution is unchanged.

use crate::{
    Host, Options,
    machine::{Machine, Outcome as RunOutcome},
};
use alloy_primitives::U256;
use solar_evmir::ir::Module;
use solar_interface::{ColorChoice, Session, source_map::FileName};
use std::collections::BTreeMap;

/// Incoming state at the first instruction, after any entry JUMPDEST.
#[derive(Default)]
pub struct Input {
    /// Stack in top-first order.
    pub stack: Vec<U256>,
    /// Materialized prefix, at most the active memory size.
    pub memory: Vec<u8>,
    /// Active byte count, word aligned and at most 16 MiB.
    pub memory_size: usize,
    /// Explicit context sizes; calldata bytes are not supplied by this entry.
    pub calldata_size: U256,
    /// Explicit return-data size; its bytes are not supplied by this entry.
    pub returndata_size: U256,
    /// Optional gas limit, separate from interpreter work fuel.
    pub gas: Option<U256>,
    /// Resolved block offsets and assembled PUSH width classes for charging label pushes,
    /// keyed by textual label. A `None` class is an omitted push (a layout fallthrough).
    pub label_offsets: Option<BTreeMap<u32, (usize, Option<u8>)>>,
}

/// Boundary reached by a window.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A block's stable textual label, or the symbolic fallthrough edge.
    Edge(Option<usize>),
    /// Exact successful output bytes.
    Success(Vec<u8>),
    /// Exact reverted output bytes.
    Revert(Vec<u8>),
    /// An exceptional halt.
    Halt(crate::Halt),
    /// Unsupported behavior or an interpreter resource limit.
    Unsupported(String),
}

/// Observations at the window boundary.
#[derive(Debug, PartialEq, Eq)]
pub struct Execution {
    /// Boundary reached.
    pub outcome: Outcome,
    /// Outgoing stack, top first.
    pub stack: Vec<U256>,
    /// First 256 memory bytes, padded without expansion.
    pub memory: Vec<u8>,
    /// Active memory size in bytes.
    pub memory_size: usize,
    /// Remaining gas when charging is enabled.
    pub gas: Option<U256>,
}

/// Replays the first block without entering its successors.
pub fn run(text: &str, input: Input, options: Options) -> Result<Execution, String> {
    run_window(text, None, input, options)
}

/// Replays a complete block in its original module, identified by stable textual label.
pub fn run_window(
    text: &str,
    label: Option<&str>,
    input: Input,
    options: Options,
) -> Result<Execution, String> {
    replay(text, label, input, options, false)
}

/// Replays all reachable blocks from a stable entry until a real terminal outcome.
/// The original interpreter follows transfers; no imported CFG recipe is supplied.
pub fn run_region(
    text: &str,
    label: &str,
    input: Input,
    options: Options,
) -> Result<Execution, String> {
    replay(text, Some(label), input, options, true)
}

fn replay(
    text: &str,
    label: Option<&str>,
    input: Input,
    options: Options,
    region: bool,
) -> Result<Execution, String> {
    if input.stack.len() > 1024
        || input.memory_size > (1 << 24)
        || !input.memory_size.is_multiple_of(32)
        || input.memory.len() > input.memory_size
    {
        return Err("invalid or oversized window state".into());
    }
    let sess = Session::builder().with_buffer_emitter(ColorChoice::Never).build();
    sess.enter_sequential(|| {
        let file = sess
            .source_map()
            .new_source_file(FileName::Custom("replay.evmir".into()), text)
            .map_err(|e| e.to_string())?;
        let module =
            Module::parse(&sess, &file).map_err(|_| "cannot parse EVM IR replay".to_owned())?;
        let selected = if let Some(label) = label {
            let label = label
                .strip_prefix("bb")
                .ok_or("invalid replay label")?
                .parse::<u32>()
                .map_err(|e| e.to_string())?;
            let (id, _) = module
                .blocks
                .iter_enumerated()
                .find(|(_, block)| block.label == label)
                .ok_or("missing replay block")?;
            let heights = solar_evmir::ir::verify::Verifier::stack_entry_exact_depths(
                &module,
                options.evm_version,
            );
            if heights[id] != Some(input.stack.len()) {
                return Err("unproved replay entry height".into());
            }
            Some(id)
        } else {
            None
        };
        Machine::new(&module, options.evm_version).replay(input, options.fuel, selected, region)
    })
}

pub(crate) struct Unknown;
impl Host for Unknown {
    fn read(&mut self, _: u8, _: &[U256]) -> Option<U256> {
        None
    }
    fn storage(&mut self, _: U256) -> U256 {
        U256::ZERO
    }
}

pub(crate) fn outcome(result: Result<Option<usize>, RunOutcome>) -> Outcome {
    match result {
        Ok(target) => Outcome::Edge(target),
        Err(RunOutcome::Return(data)) => Outcome::Success(data),
        Err(RunOutcome::Stop) => Outcome::Success(Vec::new()),
        Err(RunOutcome::Revert(data)) => Outcome::Revert(data),
        Err(RunOutcome::Halt(halt)) => Outcome::Halt(halt),
        Err(RunOutcome::Limit(limit)) => Outcome::Unsupported(format!("window limit: {limit:?}")),
        Err(RunOutcome::Unsupported(reason)) => Outcome::Unsupported(reason.into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Halt;
    use solar_config::EvmVersion;

    fn options() -> Options {
        Options { evm_version: EvmVersion::Cancun, fuel: 10_000 }
    }

    #[test]
    fn codecopy_charges_its_length() {
        let text = "@module test
bb0:
  push 32
  push 2000000
  push 0
  codecopy
  stop
";
        let input = Input { gas: Some(U256::from(16)), ..Input::default() };
        let execution = run_window(text, None, input, options()).unwrap();
        assert_eq!(execution.outcome, Outcome::Halt(Halt::OutOfGas));
    }

    #[test]
    fn codecopy_from_absolute_code_offsets_checks_layouts() {
        let text = "@module test
bb0:
  push 1
  push 4
  push 0
  codecopy
  push 32
  push 0
  return
";
        let execution = run_window(text, None, Input::default(), options()).unwrap();
        assert!(
            matches!(
                execution.outcome,
                Outcome::Unsupported(ref reason)
                    if reason == "a result that depends on the code layout"
            ),
            "{execution:?}"
        );
    }

    #[test]
    fn region_charges_reached_jumpdests() {
        let text = "@module test
bb0:
  push bb1
  jump
bb1:
  stop
";
        let input = Input { gas: Some(U256::from(11)), ..Input::default() };
        let execution = run_region(text, "bb0", input, options()).unwrap();
        assert_eq!(execution.outcome, Outcome::Halt(Halt::OutOfGas));
    }

    #[test]
    fn encoded_push_uses_its_layout_value() {
        let text = "@module test
bb0:
  push bb0
  pop
  stop
";
        let input = Input { gas: Some(U256::from(4)), ..Input::default() };
        let execution = run_window(text, None, input, options()).unwrap();
        assert!(
            matches!(
                execution.outcome,
                Outcome::Unsupported(ref reason)
                    if reason == "a result that depends on the code layout"
            ),
            "{execution:?}"
        );
    }

    #[test]
    fn compared_block_address_is_layout_dependent() {
        let text = "@module test
bb0:
  push bb1
  push 2
  eq
  stop
bb1:
  stop
";
        let execution = run_window(text, None, Input::default(), options()).unwrap();
        assert!(
            matches!(
                execution.outcome,
                Outcome::Unsupported(ref reason)
                    if reason == "observes a code label, which only assembly places"
            ),
            "{execution:?}"
        );
    }

    #[test]
    fn compared_data_address_is_layout_dependent() {
        let text = "@module test
@data
  0: hex\"1122\"
bb0:
  push_data 0
  push 0
  eq
  stop
";
        let execution = run_window(text, None, Input::default(), options()).unwrap();
        assert!(
            matches!(
                execution.outcome,
                Outcome::Unsupported(ref reason)
                    if reason == "observes a data address, which only assembly places"
            ),
            "{execution:?}"
        );
    }

    #[test]
    fn exp_does_not_price_a_deferred_data_address() {
        let text = "@module test
@data
  Child_0: creation_code \"a.sol:Child\"
bb0:
  push_data 0
  push 2
  exp
  pop
  stop
";
        let input = Input { gas: Some(U256::from(1_000_000)), ..Input::default() };
        let execution = run_window(text, None, input, options()).unwrap();
        assert!(
            matches!(
                execution.outcome,
                Outcome::Unsupported(ref reason)
                    if reason == "observes a data address, which only assembly places"
            ),
            "{execution:?}"
        );
    }

    #[test]
    fn deferred_data_address_is_not_a_live_out_word() {
        let text = "@module test
@data
  Child_0: creation_code \"a.sol:Child\"
bb0:
  push_data 0
  push bb1
  jump
bb1:
  stop
";
        let execution = run_window(text, None, Input::default(), options()).unwrap();
        assert!(
            matches!(
                execution.outcome,
                Outcome::Unsupported(ref reason)
                    if reason == "a layout-dependent word reaches an outgoing stack"
            ),
            "{execution:?}"
        );
    }
}
