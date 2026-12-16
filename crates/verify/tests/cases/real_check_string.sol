// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A string literal that spells `real(` in a @custom:check is no call of `real`: the check is
// executable, and `--instrument` writes it as an instrumented revert.
contract RealCheckString {
    /// @custom:check keccak256("real(") == keccak256("real(")
    /// @custom:ensures result == x
    function ok_check_string(uint256 x) public pure returns (uint256) {
        return x;
    }
}
