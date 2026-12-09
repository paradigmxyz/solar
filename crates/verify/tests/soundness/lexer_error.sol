// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// ok's ensures has a token the lexer rejects (`#`); the parser recovers `result == x` past it.
// The oracle must not check a spec other than the one written: the run gives no result.
contract LexerError {
    /// @custom:ensures result == x #
    function ok(uint8 x) external pure returns (uint256 result) {
        result = x;
    }
}
