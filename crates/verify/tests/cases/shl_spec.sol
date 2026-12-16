// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A spec's << by a symbolic amount is exact: it wraps where code wraps (at 256 bits for an
// integer, at the operand's width for a typed value), and is 0 from 256 on.
library ShlSpec {
    /// @custom:ensures result == x << s
    function ok_shl(uint256 x, uint256 s) internal pure returns (uint256 result) {
        return x << s;
    }

    /// @custom:requires bit < 128
    /// @custom:ensures result == b | (1 << bit)
    function ok_setbit(uint128 b, uint256 bit) internal pure returns (uint128 result) {
        return uint128(b | (1 << bit));
    }

    /// @custom:requires s >= 256
    /// @custom:ensures (x << s) == 0
    function ok_past_width(uint256 x, uint256 s) internal pure {}

    /// @custom:ensures (1 << s) == 2 ** s
    function bad_no_wrap(uint256 s) internal pure {}

    /// @custom:ensures result == x * 2 ** s
    function bad_unwrapped(uint256 x, uint256 s) internal pure returns (uint256 result) {
        return x << s;
    }
}
