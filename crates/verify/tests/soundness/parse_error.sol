// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The body does not parse: the run cannot start, which says nothing of whether the file
// verifies.
contract ParseError {
    /// @custom:ensures result == x
    function id(uint256 x) external pure returns (uint256 result) {
        result = x +;
    }
}
