// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A recursive function with a function-level @custom:decreases measure: the measure is proved
// at each recursive call. Ghost code may not call it: specs check no measure.
library W {
    /// @custom:requires x > -1e30 && x < 1e30
    /// @custom:ensures result >= 1
    /// @custom:decreases x < 0 ? 1 : 0
    function wExp(int256 x) internal pure returns (uint256 result) {
        unchecked {
            if (x < 0) {
                return 1e36 / wExp(-x) + 1;
            }
            return uint256(x) + 1;
        }
    }

    /// @custom:requires x > -1e30 && x < 1e30
    /// @custom:ensures result >= 1
    function price(int256 x) internal pure returns (uint256 result) {
        return wExp(x);
    }

    // expect: the decreases measure of recursive `bad_measure` must stay >= 0
    /// @custom:ensures result >= 1
    /// @custom:decreases n
    function bad_measure(uint256 n) internal pure returns (uint256 result) {
        if (n == 0) return 1;
        return bad_measure(n);
    }

    // the measure is read at the function's entry, not after the body changed the argument
    // expect: the decreases measure of recursive `bad_reassigned` must stay >= 0
    /// @custom:requires n < 100
    /// @custom:ensures result >= 1
    /// @custom:decreases n
    function bad_reassigned(uint256 n) internal pure returns (uint256 result) {
        if (n == 0) return 1;
        n = n + 1;
        return bad_reassigned(n - 1);
    }

}
