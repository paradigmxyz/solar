// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A recursive call takes the callee's succeeds-if by induction on the measure only when it calls
// the very function being proved: two overloads that call each other, each with a measure that
// decreases at its own call, recurse forever, so neither proves it returns.
library R {
    /// @custom:requires n == 0
    /// @custom:succeeds-if true
    /// @custom:decreases n == 0 ? 0 : 1
    function bad_f(uint256 n) internal pure returns (uint256) {
        uint256 r = bad_f(int256(1));
        return r;
    }

    /// @custom:requires n == 1
    /// @custom:succeeds-if true
    /// @custom:decreases n == 1 ? 0 : 1
    function bad_f(int256 n) internal pure returns (uint256) {
        uint256 r = bad_f(uint256(0));
        return r;
    }
}
