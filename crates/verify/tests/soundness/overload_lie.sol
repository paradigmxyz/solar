// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Both overloads of f break their ensures. A verifier that claims only the first is caught on
// that very declaration: the refusal of its sibling does not make the claim conditional.
contract OverloadLie {
    /// @custom:ensures result == 1
    function f(uint256) external pure returns (uint256 result) {
        result = 0;
    }

    /// @custom:ensures result == 1
    function f(int256) external pure returns (uint256 result) {
        result = 0;
    }

    /// @custom:ensures result == x + 1
    function g(uint8 x) external pure returns (uint256 result) {
        result = uint256(x) + 1;
    }
}
