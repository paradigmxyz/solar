// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// pick is proved, and its only spec is a succeeds-if no sample satisfies: returns don't test it,
// so the run has no evidence about the proof and must not pass. g is exercised.
contract SucceedsOnly {
    /// @custom:succeeds-if x == 123456789123456789123456789
    function pick(uint256 x) external pure returns (uint256 result) {
        result = x;
    }

    /// @custom:ensures result == x + 1
    function g(uint8 x) external pure returns (uint256 result) {
        result = uint256(x) + 1;
    }
}
