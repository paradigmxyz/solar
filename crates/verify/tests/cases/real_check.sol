// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `real` is proof-only: a `@custom:check` becomes a `require` of code, which cannot use it. Such a
// check is an error of the file, so nothing in it is verified.
contract RealCheck {
    /// @custom:check real(x) / 2 * 2 == x
    /// @custom:ensures result == x
    function bad_check(uint256 x) public pure returns (uint256) {
        return x;
    }

    function bad_check_stmt(uint256 x) public pure returns (uint256) {
        /// @custom:check real(x) / 2 * 2 == x
        uint256 y = x;
        return y;
    }
}
