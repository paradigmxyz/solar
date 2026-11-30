// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Whether a @custom:check calls `real` is read from the parsed check: a comment between the name
// and its `(` hides no call, so `--instrument` writes no `require` of it.
contract RealCheckParsed {
    // expect: `real` is proof-only, and a @custom:check runs as a `require` of code
    /// @custom:check real /**/ (x) / 2 * 2 == x
    /// @custom:ensures result == x
    function bad_check_comment(uint256 x) public pure returns (uint256) {
        return x;
    }
}
