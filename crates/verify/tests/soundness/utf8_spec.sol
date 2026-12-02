// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// ok's ensures ends in a comment with a two-byte character: planning its mutants must step over
// it, not stop the run.
contract Utf8 {
    /// @custom:ensures result == x // é
    function ok(uint8 x) external pure returns (uint256 result) {
        result = x;
    }
}
