// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A @custom:check becomes a `require` of code, and the proof assumes the builtin enforces it.
// Where the code declares `require`, the check would call that declaration instead, so the check
// is an error of the file, and nothing in it is verified.
function require(bool, string memory) pure {}

contract CheckRequireDeclared {
    /// @custom:check x < 1000
    /// @custom:ensures result < 1000
    function bad_check(uint256 x) public pure returns (uint256) {
        return x;
    }

    /// @custom:ensures result < 1000
    function bad_check_stmt(uint256 x) public pure returns (uint256) {
        /// @custom:check x < 1000
        uint256 y = x;
        return y;
    }
}
