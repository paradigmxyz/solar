// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// `x << k` reads as solar-verify reads it in a spec: the unbounded product `x * 2^k` for a signed
// `x`, and that product modulo 2^256 (`.shl`) otherwise.
contract C {
    /// @custom:ensures (int8(-1) << 1) == -2
    function negative_literal() external pure {}

    /// @custom:ensures a < 0 ==> (a << 1) < 0
    function signed_param(int8 a) external pure {}

    /// @custom:ensures (x << 1) == (x << 1) && (x >> 3) <= x
    function unsigned_param(uint256 x) external pure {}

    // Past a word's 256 bits the product's power is written, not built.
    /// @custom:ensures (int8(-1) << 300) < 0
    function wide_amount() external pure {}
}
