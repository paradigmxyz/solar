// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// outer's proof reaches inner's contract through a modifier argument, and inner, whose
// postconditions contradict each other, is refused.
contract ModifierArg {
    modifier pass(uint256) {
        _;
    }

    /// @custom:ensures result == 1
    function outer(uint256 x) public pure pass(inner(x)) returns (uint256 result) {
        result = 0;
    }

    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function inner(uint256) internal pure returns (uint256 result) {
        result = 0;
    }
}
