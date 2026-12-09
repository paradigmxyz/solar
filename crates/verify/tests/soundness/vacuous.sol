// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// pick is proved, but no sample satisfies its requires: the oracle never evaluates its ensures,
// so the run has no evidence about the proof and must not pass.
contract Vacuous {
    /// @custom:requires x == 123456789123456789123456789
    /// @custom:ensures result == x
    function pick(uint256 x) external pure returns (uint256 result) {
        result = x;
    }
}
