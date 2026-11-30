// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `real` is proof-only: a `@custom:check` becomes a `require` of code, which cannot use it.
contract RealCheck {
    // expect: `real` is proof-only, and a @custom:check runs as a `require` of code
    /// @custom:check real(x) / 2 * 2 == x
    /// @custom:ensures result == x
    function bad_check(uint256 x) public pure returns (uint256) {
        return x;
    }

    // expect: `real` is proof-only, and a @custom:check runs as a `require` of code
    function bad_check_stmt(uint256 x) public pure returns (uint256) {
        /// @custom:check real(x) / 2 * 2 == x
        uint256 y = x;
        return y;
    }

    /// @custom:check x / 2 * 2 <= x
    /// @custom:ensures result == x
    function ok_check(uint256 x) public pure returns (uint256) {
        return x;
    }
}
