// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The verifier's rows name both overloads Overloads.f: the one taking an int256 is refused and has
// a counterexample, and that must not count against the proof of the other. g is proved apart.
contract Overloads {
    /// @custom:ensures result == 1
    function f(uint256) external pure returns (uint256 result) {
        result = 1;
    }

    /// @custom:ensures result == 1
    function f(int256) external pure returns (uint256 result) {
        result = 0;
    }

    /// A proof the oracle exercises, so the run has evidence.
    /// @custom:ensures result == x + 1
    function g(uint8 x) external pure returns (uint256 result) {
        result = uint256(x) + 1;
    }
}
