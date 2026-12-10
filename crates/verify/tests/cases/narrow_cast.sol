// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Narrowing conversions the interval analysis cannot settle are named, with the equation that
// the value is kept when it is in range: an encoding of the same semantics, so what wraps still
// wraps.
library U {
    function toUint128(uint256 x) internal pure returns (uint128) {
        require(x <= type(uint128).max);
        return uint128(x);
    }
}

contract NarrowCast {
    uint128 total;

    function ok_toUint128(uint256 add) public {
        uint256 before = total;
        total = U.toUint128(before + add);
        /// @custom:assert total == before + add
    }

    /// @custom:ensures result == x
    function ok_inRange(uint256 x) public pure returns (uint128 result) {
        require(x < 2 ** 100);
        result = uint128(x);
    }

    /// @custom:ensures result == x - 2 ** 128
    function ok_wraps(uint256 x) public pure returns (uint128 result) {
        require(x >= 2 ** 128 && x < 2 ** 129);
        result = uint128(x);
    }

    /// @custom:ensures result == -1
    function ok_signedWraps(uint256 x) public pure returns (int8 result) {
        require(x == 255);
        result = int8(int256(x));
    }

    // Out of range, the conversion is not the value.
    /// @custom:ensures result == x
    function bad_outOfRange(uint256 x) public pure returns (uint128 result) {
        require(x > 0);
        result = uint128(x);
    }

    // Nor is a signed one.
    /// @custom:ensures result == y
    function bad_signedOutOfRange(int256 y) public pure returns (int8 result) {
        require(y > 0);
        result = int8(y);
    }
}
