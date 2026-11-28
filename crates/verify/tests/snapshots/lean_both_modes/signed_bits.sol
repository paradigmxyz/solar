// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Bit operators read their result as solar-verify does in a spec: signed when an operand is
// signed (an `intN` value, or an untyped one written negated), over the width that holds both
// typed operands, else 256 bits; the word itself otherwise.
contract C {
    int8 s;
    uint16 w;

    /// @custom:ensures a < 0 && b < 0 ==> (a & b) < 0
    function both_signed(int8 a, int8 b) external pure {}

    /// @custom:ensures (a | b) == (a | b)
    function mixed_width(int8 a, uint16 b) external pure {}

    // False, and refuted by solar-verify: with `-1` the result reads as a signed 256-bit value,
    // so x >= 2^255 gives x - 2^256. The export states the same reading.
    /// @custom:ensures (x & -1) == x
    function refuted_negative_literal(uint256 x) external pure {}

    /// @custom:ensures ((x - y) ^ z) == ((x - y) ^ z)
    function computed_negated(uint256 x, uint256 y, uint256 z) external pure {}

    /// @custom:ensures (x & 0xff) <= 0xff
    function unsigned_only(uint256 x) external pure {}

    /// @custom:ensures (s ^ old(s)) == (s ^ old(s))
    function state_signed() external {
        s = -s;
    }

    /// @custom:ensures forall int16 k :: (k & 0) == 0
    function binder_signed() external pure {}

    function low(int8 a) public pure returns (int8) {
        return a & -128;
    }

    function steps(int8 a) public pure returns (int8) {
        int8 b = a | 1;
        return b ^ a;
    }

    /// @custom:ensures low(a) == low(a) && steps(a) == steps(a)
    function helpers(int8 a) external pure {}
}
