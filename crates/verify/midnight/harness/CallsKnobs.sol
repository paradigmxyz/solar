// SPDX-License-Identifier: MIT
// Environment knobs for the calls-area spec trees (alt/*.spec): each is an
// opaque spec function, so every proof holds for all of its values. They stand
// for Certora's per-rule persistent ghosts (singleRevertingOracle,
// forceTransferRevert, ...), and unlike contract ghosts they keep their value
// across external calls.
pragma solidity ^0.8.0;

library CallsKnobs {
    /// The oracle whose price() reverts (Certora's singleRevertingOracle).
    /// @custom:opaque
    function revertingOracle() internal pure returns (address) {
        return address(0);
    }

    /// The collateral index whose oracle reverts (Certora's revertingCollateralIndex).
    /// @custom:opaque
    function revertingIndex() internal pure returns (uint256) {
        return 0;
    }

    /// The oracle whose price() returns 0 (Certora's singleZeroOracle).
    /// @custom:opaque
    function zeroOracle() internal pure returns (address) {
        return address(0);
    }

    /// Every oracle's price() returns 0 (Certora's forceOracleReturnZero).
    /// @custom:opaque
    function allOraclesZero() internal pure returns (bool) {
        return false;
    }

    /// Every token's transferFrom reverts (Certora's forceTransferFromRevert).
    /// @custom:opaque
    function transferFromReverts() internal pure returns (bool) {
        return false;
    }

    /// Every token's transfer reverts (Certora's forceTransferRevert).
    /// @custom:opaque
    function transferReverts() internal pure returns (bool) {
        return false;
    }

    /// Every callback and ratifier returns something other than CALLBACK_SUCCESS
    /// (Certora's forceCallbackBadReturn).
    /// @custom:opaque
    function callbackBad() internal pure returns (bool) {
        return false;
    }

    /// Enter gates refuse credit increases (Certora's !ghostCanIncreaseCredit(gate)).
    /// @custom:opaque
    function creditGateBlocks() internal pure returns (bool) {
        return false;
    }

    /// Enter gates refuse debt increases (Certora's !ghostCanIncreaseDebt(gate)).
    /// @custom:opaque
    function debtGateBlocks() internal pure returns (bool) {
        return false;
    }

    /// Liquidator gates refuse (Certora's !ghostCanLiquidate(gate)).
    /// @custom:opaque
    function liquidatorGateBlocks() internal pure returns (bool) {
        return false;
    }
}
