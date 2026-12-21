// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A quantified invariant of 22 binders with 8 candidate keys each: grounding it would take 8^22
// instances, more than a machine word counts, so it is not grounded (and nothing overflows).
/// @custom:invariant forall uint256 x0, uint256 x1, uint256 x2, uint256 x3, uint256 x4, uint256 x5, uint256 x6, uint256 x7, uint256 x8, uint256 x9, uint256 x10, uint256 x11, uint256 x12, uint256 x13, uint256 x14, uint256 x15, uint256 x16, uint256 x17, uint256 x18, uint256 x19, uint256 x20, uint256 x21 :: m[x0] <= total && m[x1] <= total && m[x2] <= total && m[x3] <= total && m[x4] <= total && m[x5] <= total && m[x6] <= total && m[x7] <= total && m[x8] <= total && m[x9] <= total && m[x10] <= total && m[x11] <= total && m[x12] <= total && m[x13] <= total && m[x14] <= total && m[x15] <= total && m[x16] <= total && m[x17] <= total && m[x18] <= total && m[x19] <= total && m[x20] <= total && m[x21] <= total
contract C {
    mapping(uint256 => uint256) m;
    uint256 total;

    /// @custom:ensures m[0] <= total && m[1] <= total && m[2] <= total && m[3] <= total && m[4] <= total && m[5] <= total && m[6] <= total && m[7] <= total
    function ok_read() external view {}

    function grow(uint256 x) external {
        total += x;
    }
}
