//! Gas reserves used by MIR call lowering.

use crate::mir::{FunctionBuilder, ValueId};
use solar_config::EvmVersion;

/// Homestead's `CALL` base cost plus the `SUB` and the call setup emitted after `GAS`.
///
/// 40 for the call itself and 10 for the three-gas `SUB` and the pushes between the `GAS` and the
/// `CALL`. That leaves seven gas of the reserve for the call's own memory expansion, at most two
/// words, so the output area has to be touched before the reserve is computed; see
/// `FunctionLowerer::touch_call_output_area` in the function lowering.
///
/// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/ExpressionCompiler.cpp#L2922>
const PRE_TANGERINE_CALL_GAS_RESERVE: u64 = 50;

/// Extra gas a pre-Tangerine call is charged for transferring value.
///
/// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libevmasm/GasMeter.h#L150>
const PRE_TANGERINE_VALUE_TRANSFER_GAS_RESERVE: u64 = 9_000;

/// Extra gas a pre-Tangerine call is charged for creating the callee's account.
///
/// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libevmasm/GasMeter.h#L151>
const PRE_TANGERINE_NEW_ACCOUNT_GAS_RESERVE: u64 = 25_000;

/// Returns the `gas` operand of an external call that forwards the gas left.
///
/// From EIP-150 on the call caps a larger argument at all but a 64th of the gas left, so the
/// operand is the gas left. Before it a gas argument larger than the gas left aborts the call, so
/// the operand withholds everything the `CALL` itself is charged: the call base cost, the
/// value-transfer cost when the call sends value, and the account-creation cost when the callee
/// is not already known to exist.
///
/// Everything emitted between the `GAS` and the call runs on the withheld gas, so the caller must
/// materialize this immediately before the call, with the argument encoding and the memory the
/// call needs already done. This is also where solc reads the gas left.
///
/// Reference: <https://github.com/argotorg/solidity/blob/f401782df49be312ea4ef52a2d467cf5183b5906/libsolidity/codegen/ExpressionCompiler.cpp#L2922-L2926>
pub(crate) fn forwarded_call_gas(
    builder: &mut FunctionBuilder<'_>,
    evm_version: EvmVersion,
    sends_value: bool,
    may_create_account: bool,
) -> ValueId {
    if evm_version.can_overcharge_gas_for_call() {
        return builder.gas();
    }
    // gas = sub(gas(), reserve)
    let mut reserve = PRE_TANGERINE_CALL_GAS_RESERVE;
    if sends_value {
        reserve += PRE_TANGERINE_VALUE_TRANSFER_GAS_RESERVE;
    }
    if may_create_account {
        reserve += PRE_TANGERINE_NEW_ACCOUNT_GAS_RESERVE;
    }
    let gas = builder.gas();
    let reserve = builder.imm(reserve);
    builder.sub(gas, reserve)
}
