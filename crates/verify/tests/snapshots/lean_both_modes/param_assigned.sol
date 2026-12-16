// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// An ensures reads a value parameter as the caller passed it, as solar-verify's postconditions do,
// though the body reassigns it: `a` is `.arg 0`. (`f`'s ensures is false, and both refute it.)
contract C {
    uint256 x;
    /// @custom:ensures x == a
    function f(uint256 a) external { a = a + 1; x = a; }

    /// @custom:ensures result == 2 * a
    function k(uint256 a) external pure returns (uint256 result) {
        a = a * 2;
        return a;
    }
}
