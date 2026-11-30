// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Both overloads of f are proved. The oracle can exercise f(uint256) but not f(bytes): samples of
// one overload are no evidence for the other's proof, so the run must not pass.
contract OverloadUntestable {
    /// @custom:ensures result == x
    function f(uint256 x) external pure returns (uint256 result) {
        result = x;
    }

    /// @custom:ensures result == b.length
    function f(bytes memory b) external pure returns (uint256 result) {
        result = b.length;
    }
}
