// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The import namespaces its names, which verification refuses, and the body has a character the
// lexer rejects (`€`), which the parser skips: the file is broken, not refused.
import "./checked.sol" as Checked;

contract LexErrorRefused {
    /// @custom:ensures result == x
    function id(uint256 x) external pure returns (uint256 result) {
        result = x; €
    }
}
