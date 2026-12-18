// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A stray token the lexer rejects in a function body: the parser recovers past it, and the
// check must fail on the error rather than test the recovered program.
contract SrcLex {
    /// @custom:trusted
    /// @custom:ensures result == x
    function ok(uint8 x) public pure returns (uint256 result) {
        result = x; #
    }
}
