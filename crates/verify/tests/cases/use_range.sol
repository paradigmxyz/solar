// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A lemma is proved for parameter values in their types' ranges, so a use must pass such values:
// a use at 0 - 1 (a spec integer, -1) would otherwise assume nonneg's ensures there.
library L {
    /// @custom:ensures x >= 0
    function nonneg(uint256 x) internal pure {}

    /// @custom:ensures x + 1 > x
    function succ(uint256 x) internal pure {}
}

contract UseRange {
    // expect: argument `x` of lemma `nonneg` is out of its type's range
    /// @custom:ensures false
    function bad_neg() public pure {
        /// @custom:use L.nonneg(0 - 1)
        return;
    }

    /// @custom:ensures result + 1 > result
    function ok_in_range(uint256 a) public pure returns (uint256 result) {
        /// @custom:use L.succ(a)
        result = a;
    }
}
