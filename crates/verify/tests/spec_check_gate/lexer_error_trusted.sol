// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The ensures has a token the lexer rejects (`#`); the parser recovers `result == x` past it.
// The spec as written is not what is checked, so the run must fail.
contract LexerError {
    /// @custom:trusted
    /// @custom:ensures result == x #
    function ok(uint8 x) public pure returns (uint256 result) {
        result = x;
    }
}
